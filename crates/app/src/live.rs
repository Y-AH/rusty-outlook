//! One serial worker owns the provider, mailbox and optional synthetic store.
//! Cancellation closes a live pipe on shutdown. Switching views supersedes
//! outstanding work without interrupting a framed Chromium response.
mod arrivals;
pub(crate) mod mcp;
mod retention;
mod write;
use crate::{
    demo,
    synthetic::{Config, Failure, Provider, Scenario},
};
use outlook_core::{
    Change, ConversationId, FolderId, FolderUpdate, Item, ItemId, Mailbox, Page, PageOutcome,
    Position,
};
use outlook_web::{Access, Capabilities, Error, Session, State};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
pub use write::Mutation;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    OpenInbox,
    Write(Mutation),
    Draft(Arc<outlook_web::DraftCommand>),
    Transfer(Arc<outlook_web::Transfer>),
    Calendar(Arc<outlook_web::CalendarCommand>),
    More,
    Thread(ConversationId),
    Message(ConversationId, ItemId),
    Retry(ConversationId, ItemId),
    Refresh(Option<ConversationId>),
}

/// The displayed page and the operation results are independent. A new
/// Inbox view is committed only with the corresponding replacement rows.
#[derive(Clone, Default)]
pub struct Mode {
    pub startup_page: bool,
    pub access: Capabilities,
    pub roles: Arc<HashMap<FolderId, outlook_web::FolderRole>>,
    // These references and bodies belong only to this startup page.
    pub messages: Arc<HashMap<ConversationId, InboxMessage>>,
    pub label_policy: Option<Arc<outlook_web::LabelPolicy>>,
}

#[derive(Clone)]
pub enum InboxMessage {
    Available(ItemId),
    Open(Arc<Item>),
    NoText,
}

impl Mode {
    fn replace_messages(&mut self, ids: HashMap<ConversationId, ItemId>) {
        self.messages = Arc::new(
            ids.into_iter()
                .map(|(id, item)| (id, InboxMessage::Available(item)))
                .collect(),
        );
    }

    pub fn permits(&self, action: &Action) -> bool {
        match action {
            Action::Write(_) | Action::Draft(_) | Action::Transfer(_) => {
                !self.startup_page && self.access.lists == Access::Verified
            }
            Action::Calendar(_) => true,
            Action::OpenInbox => self.startup_page && self.access.lists != Access::Unavailable,
            Action::More => !self.startup_page && self.access.lists == Access::Verified,
            Action::Thread(_) => self.access.threads != Access::Unavailable,
            Action::Message(id, item) => {
                self.startup_page
                    && self.access.items != Access::Unavailable
                    && matches!(self.messages.get(id), Some(InboxMessage::Available(key)) if key == item)
            }
            Action::Retry(..) => self.access.items != Access::Unavailable,
            Action::Refresh(_) => true,
        }
    }
}

struct Request {
    serial: u64,
    folder: FolderId,
    action: Action,
}

pub enum Update {
    Transfer(u64, outlook_web::TransferResult),
    Draft(u64, Box<outlook_web::DraftResult>),
    Calendar(u64, Box<outlook_web::CalendarResult>),
    SigningIn,
    Snapshot {
        serial: u64,
        mail: Box<Mailbox>,
        address: String,
        status: &'static str,
        mode: Mode,
    },
    Stale(u64, &'static str),
    Limited(u64, Capabilities, &'static str),
    Failed(Error),
    Unavailable(Failure),
}

#[derive(Default)]
struct Cancellation {
    stop: Arc<AtomicBool>,
    serial: AtomicU64,
    cancel_file: AtomicBool,
}

impl Cancellation {
    fn current(&self, id: u64) -> bool {
        !self.stop.load(Ordering::Acquire) && self.serial.load(Ordering::Acquire) == id
    }

    fn pause(&self, id: u64, ticks: usize) -> bool {
        for _ in 0..ticks {
            if !self.current(id) {
                return false;
            }
            thread::sleep(Duration::from_millis(25));
        }
        self.current(id)
    }
}

pub struct Worker {
    pub hub: crate::mcp::Hub,
    commands: mpsc::Sender<Request>,
    cancel: Arc<Cancellation>,
    join: Option<thread::JoinHandle<()>>,
}

impl Worker {
    pub fn start(
        config: Option<Config>,
        interactive: bool,
    ) -> (Self, async_channel::Receiver<Update>) {
        let (commands, incoming) = mpsc::channel();
        let (updates, receiver) = async_channel::unbounded();
        let cancel = Arc::new(Cancellation::default());
        let stop = cancel.clone();
        let (hub, reads) = crate::mcp::Hub::new();
        let reader_hub = hub.clone();
        let join = thread::spawn(move || {
            let result = run(
                config,
                interactive,
                &stop,
                incoming,
                &updates,
                &reader_hub,
                reads,
            );
            reader_hub.stop();
            if let Err(error) = result {
                if config.is_none()
                    && matches!(
                        error,
                        Error::Expired | Error::AccessDenied | Error::Identity
                    )
                {
                    let _ = outlook_store::ProtectedCache::clear_system();
                }
                if config.is_none() && !stop.stop.load(Ordering::Acquire) {
                    report(description(State::Failed(error)));
                }
                let _ = updates.send_blocking(Update::Failed(error));
            }
        });
        (
            Self {
                hub,
                commands,
                cancel,
                join: Some(join),
            },
            receiver,
        )
    }

    pub fn invalidate(&self) -> u64 {
        self.cancel.serial.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn file_cancelled(&self) -> bool {
        self.cancel.cancel_file.load(Ordering::Acquire)
    }

    pub fn cancel_file(&self) {
        self.cancel.cancel_file.store(true, Ordering::Release);
    }

    pub fn request(&self, folder: FolderId, action: Action) -> u64 {
        let serial = self.invalidate();
        self.cancel.cancel_file.store(false, Ordering::Release);
        let _ = self.commands.send(Request {
            serial,
            folder,
            action,
        });
        serial
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.stop.store(true, Ordering::Release);
        self.hub.stop();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

enum Source {
    Browser(Box<Session>),
    OfflineCache,
    Synthetic(Provider),
}

impl Source {
    fn page(&mut self, folder: &FolderId, position: &Position) -> Result<Page, Error> {
        match self {
            Self::Browser(session) => session.page(folder, position),
            Self::OfflineCache => Err(Error::Offline),
            Self::Synthetic(provider) => {
                if folder.as_str() == "archive" && !provider.config.second {
                    return demo::archive_page(position).ok_or(Error::Checkpoint);
                }
                let mail = provider.fixture();
                let folder = mail.folder(folder).ok_or(Error::Protocol)?;
                Ok(Page {
                    rows: folder.rows().to_vec(),
                    next: None,
                })
            }
        }
    }

    fn folders(&mut self) -> Result<Vec<FolderUpdate>, Error> {
        match self {
            Self::Browser(session) => session.folders(),
            Self::OfflineCache => Err(Error::Offline),
            Self::Synthetic(provider) => Ok(provider
                .fixture()
                .folders()
                .iter()
                .map(|f| FolderUpdate {
                    id: f.id.clone(),
                    unread: f.unread,
                    name: None,
                    parent: Change::Omitted,
                })
                .collect()),
        }
    }

    fn thread(
        &mut self,
        mail: &mut Mailbox,
        id: &ConversationId,
        retry: Option<&ItemId>,
        current: impl Fn() -> bool,
    ) -> Result<(), Error> {
        if !mail
            .active_folder()
            .is_some_and(|folder| folder.index_of(id).is_some())
        {
            return Ok(());
        }
        let empty = outlook_core::Thread::default();
        let thread = mail.thread(id).unwrap_or(&empty);
        if let Some(item) = retry {
            if !thread.failed().contains(item) {
                return Ok(());
            }
            let patch = match self {
                Self::Browser(session) => session.retry_item(id, thread, item)?,
                Self::OfflineCache => return Err(Error::Offline),
                Self::Synthetic(_) => demo::retry(thread),
            };
            mail.thread_mut(id.clone()).apply_items(patch);
            return Ok(());
        }
        let messages = match self {
            Self::Browser(session) => session.thread(id, thread, current)?,
            Self::OfflineCache => return Err(Error::Offline),
            Self::Synthetic(provider) if mail.thread(id).is_none() => {
                let full = provider.fixture();
                *mail.thread_mut(id.clone()) = full.thread(id).ok_or(Error::Protocol)?.clone();
                return Ok(());
            }
            Self::Synthetic(_) => demo::retry(thread),
        };
        mail.thread_mut(id.clone()).apply(messages);
        Ok(())
    }

    fn apply(
        &mut self,
        mail: &mut Mailbox,
        mode: &mut Mode,
        request: &Request,
        cancel: &Cancellation,
    ) -> Result<&'static str, Error> {
        if !mode.permits(&request.action) {
            return Err(Error::ReadUnavailable);
        }
        if mode.startup_page && !mail.active_folder().is_some_and(|f| f.id == request.folder) {
            return Err(Error::Identity);
        }
        if let Self::Synthetic(provider) = self {
            let check = match request.action {
                Action::Thread(_) => Some(&mut mode.access.threads),
                Action::Message(..) => Some(&mut mode.access.items),
                Action::OpenInbox => Some(&mut mode.access.lists),
                _ => None,
            };
            if let Some(access) = check {
                if provider.config.scenario == Scenario::Previews {
                    *access = Access::Unavailable;
                    return Err(Error::ReadUnavailable);
                }
                *access = Access::Verified;
            }
        }
        if !mail.select_folder(&request.folder) {
            return Err(Error::Identity);
        }
        let mut outcome = PageOutcome::Applied;
        let mut status = "Up to date";
        let current = || cancel.current(request.serial);
        match &request.action {
            Action::Write(_) | Action::Draft(_) | Action::Transfer(_) | Action::Calendar(_) => {
                return Err(Error::Protocol);
            } // Never enter the retry loop.
            Action::OpenInbox => {
                let page = self.page(&request.folder, &Position::Offset(0))?;
                outcome = mail.replace_page(page.rows, page.next);
                mode.startup_page = false;
                mode.messages = Arc::default();
                status = "Up to date";
            }
            Action::More => {
                if let Some(page_request) = mail.next_page() {
                    let page = self.page(&request.folder, page_request.position());
                    outcome = match page {
                        Err(Error::Checkpoint)
                            if *page_request.position() != Position::Offset(0) =>
                        {
                            let page = self.page(&request.folder, &Position::Offset(0))?;
                            mail.replace_page(page.rows, page.next)
                        }
                        result => {
                            let page = result?;
                            if *page_request.position() == Position::Offset(0) {
                                mail.replace_page(page.rows, page.next)
                            } else {
                                mail.merge_page(&page_request, page.rows, page.next)
                            }
                        }
                    };
                }
            }
            Action::Refresh(selected) if mode.startup_page => {
                if let Self::Browser(session) = self {
                    let inbox = session.refresh_previews()?;
                    mode.replace_messages(inbox.single_items);
                    let mut refreshed = inbox.mail;
                    if let Some(id) = selected
                        && let Some(previous) = mail.thread(id)
                        && refreshed
                            .active_folder()
                            .is_some_and(|f| f.index_of(id).is_some())
                    {
                        *refreshed.thread_mut(id.clone()) = previous.clone();
                    }
                    *mail = refreshed;
                } else {
                    mode.replace_messages(demo::startup_items());
                }
                if let Some(id) = selected
                    && current()
                    && mail.thread(id).is_some()
                {
                    self.thread(mail, id, None, current)?;
                }
            }
            Action::Refresh(selected) => {
                for update in self.folders()? {
                    mail.merge_folder(update);
                }
                if !cancel.current(request.serial) {
                    return Ok("Cancelled");
                }
                let previous = mail.active_folder().ok_or(Error::Identity)?.rows().len();
                let page = self.page(&request.folder, &Position::Offset(0))?;
                outcome = mail.replace_page(page.rows, page.next);
                // Rebuild the visible prefix before publishing. Cap automatic
                // continuation so one refresh cannot walk a whole live folder.
                let mut extended = false;
                for _ in 1..8 {
                    if !current() || outcome != PageOutcome::Applied {
                        break;
                    }
                    let folder = mail.active_folder().ok_or(Error::Identity)?;
                    if folder.rows().len() >= previous {
                        // Recent arrivals may have pushed the selection past
                        // the old boundary. Look one page further at most.
                        if extended
                            || selected
                                .as_ref()
                                .is_none_or(|id| folder.index_of(id).is_some())
                        {
                            break;
                        }
                        extended = true;
                    }
                    let Some(next) = mail.next_page() else {
                        break;
                    };
                    let page = self.page(&request.folder, next.position())?;
                    outcome = mail.merge_page(&next, page.rows, page.next);
                }
                if let Some(id) = selected
                    && current()
                    && mail.thread(id).is_some()
                {
                    self.thread(mail, id, None, current)?;
                }
            }
            Action::Message(id, key) => {
                if mail.thread(id).is_some()
                    || !mail
                        .active_folder()
                        .is_some_and(|f| f.index_of(id).is_some())
                {
                    return Err(Error::Checkpoint);
                }
                let message = match self {
                    Self::Browser(session) => session.inbox_message(id, key, current)?,
                    Self::OfflineCache => return Err(Error::Offline),
                    Self::Synthetic(provider) => provider
                        .fixture()
                        .thread(id)
                        .and_then(|t| {
                            t.items().iter().find(|item| {
                                item.id == *key && item.folder.as_ref() == Some(&request.folder)
                            })
                        })
                        .cloned(),
                };
                let (result, status) = match message {
                    Some(item) => (InboxMessage::Open(Arc::new(item)), "Inbox message only"),
                    None => (InboxMessage::NoText, "No complete message text"),
                };
                Arc::make_mut(&mut mode.messages).insert(id.clone(), result);
                return Ok(status);
            }
            Action::Thread(id) => {
                self.thread(mail, id, None, current)?;
                if mode.startup_page {
                    Arc::make_mut(&mut mode.messages).remove(id);
                }
            }
            Action::Retry(id, item) => self.thread(mail, id, Some(item), current)?,
        }

        if outcome == PageOutcome::Stalled {
            return Ok("Paging stalled · Refresh to restart");
        }
        if let Action::Thread(id) | Action::Retry(id, _) | Action::Refresh(Some(id)) =
            &request.action
            && mail
                .thread(id)
                .is_some_and(|t| t.truncated || t.unsupported > 0 || !t.failed().is_empty())
        {
            status = "Partial conversation";
        }
        if matches!(request.action, Action::Refresh(_)) && outcome == PageOutcome::Applied {
            mail.synced_at = Some(SystemTime::now());
        }
        Ok(status)
    }
}

pub fn invalidate_file(mail: &mut Mailbox, mode: &Mode, task: &outlook_web::Transfer) {
    use outlook_web::Transfer;
    if let Transfer::Upload(d, ..) | Transfer::Remove(d, ..) = task {
        mail.invalidate_thread(&d.version.conversation);
        for (id, r) in mode.roles.iter() {
            if *r == outlook_web::FolderRole::Drafts
                && !mail.active_folder().is_some_and(|f| f.id == *id)
            {
                mail.restore_view(id, Vec::new(), Default::default());
            }
        }
    }
}

pub fn invalidate_draft(
    mail: &mut Mailbox,
    mode: &Mode,
    command: &outlook_web::DraftCommand,
    result: &outlook_web::DraftResult,
) {
    use outlook_web::{DraftCommand as C, DraftResult as R, FolderRole};
    if matches!(command, C::Open(..)) {
        return;
    }
    if let R::Saved(saved) | R::ReviewAttachments(saved) = result {
        mail.invalidate_thread(&saved.version.conversation);
    }
    match command {
        C::Send(saved, _) => mail.invalidate_thread(&saved.version.conversation),
        C::Save(_, Some(v)) | C::CheckSent(v) | C::Discard(v) => {
            mail.invalidate_thread(&v.conversation)
        }
        _ => (),
    }
    for (id, role) in mode.roles.iter() {
        if matches!(role, FolderRole::Drafts | FolderRole::Sent)
            && !mail.active_folder().is_some_and(|f| f.id == *id)
        {
            mail.restore_view(id, Vec::new(), Default::default());
        }
    }
}

fn run(
    config: Option<Config>,
    interactive: bool,
    cancel: &Cancellation,
    commands: mpsc::Receiver<Request>,
    updates: &async_channel::Sender<Update>,
    hub: &crate::mcp::Hub,
    reads: mpsc::Receiver<crate::mcp::Request>,
) -> Result<(), Error> {
    let mut protected_cache = if config.is_none() {
        outlook_store::ProtectedCache::open().ok()
    } else {
        None
    };
    let (mut source, mut mail, address, status, mut mode) = if let Some(config) = config {
        let status = match config.scenario {
            Scenario::Expired => return Err(Error::Expired),
            Scenario::Unauthorized => return Err(Error::StartupUnauthorized),
            Scenario::Denied => return Err(Error::AccessDenied),
            Scenario::Offline => "Offline · Saved mail",
            Scenario::Interrupted => "Interrupted · Last snapshot",
            Scenario::Partial => "Partial · Open Field guide proofs",
            _ if config.persistent => "Saved mail",
            _ => "Up to date",
        };
        let mut provider = match Provider::open(config) {
            Ok(p) => p,
            Err(e) => {
                let _ = updates.send_blocking(Update::Unavailable(e));
                return Ok(());
            }
        };
        let mail = match provider.start() {
            Ok(mail) => mail,
            Err(e) => {
                let _ = updates.send_blocking(Update::Unavailable(e));
                return Ok(());
            }
        };
        let startup_page = matches!(config.scenario, Scenario::Previews | Scenario::Guarded);
        let mail = if startup_page {
            demo::startup(
                &mail,
                if config.scenario == Scenario::Guarded {
                    2
                } else {
                    6
                },
            )
        } else {
            mail
        };
        let access = if startup_page {
            Capabilities::default()
        } else {
            Capabilities {
                lists: Access::Verified,
                threads: Access::Verified,
                counts: Access::Verified,
                items: Access::Verified,
            }
        };
        let name = if config.second { "Noura" } else { "Alex" };
        let label = if config.persistent { "SQLite" } else { "Demo" };
        let mut mode = Mode {
            startup_page,
            access,
            ..Default::default()
        };
        if startup_page {
            mode.replace_messages(demo::startup_items());
        }
        (
            Source::Synthetic(provider),
            mail,
            format!("{label} · {name}"),
            status,
            mode,
        )
    } else {
        if interactive {
            report("Waiting for Microsoft sign-in");
            let _ = updates.send_blocking(Update::SigningIn);
        }
        match Session::connect(cancel.stop.clone(), interactive) {
            Ok((session, mut inbox)) => {
                let mut mode = Mode {
                    startup_page: inbox.previews_only,
                    roles: Arc::new(inbox.roles),
                    access: session.capabilities(),
                    label_policy: inbox.label_policy.map(Arc::new),
                    ..Default::default()
                };
                mode.replace_messages(inbox.single_items);
                inbox.mail.synced_at = Some(SystemTime::now());
                if let Some(cache) = protected_cache.as_mut() {
                    let _ = cache.save(&inbox.mail, &inbox.address);
                }
                (
                    Source::Browser(Box::new(session)),
                    inbox.mail,
                    inbox.address,
                    "Connected",
                    mode,
                )
            }
            Err(Error::Offline) => {
                if let Some((cached_mail, cached_addr)) = protected_cache
                    .as_mut()
                    .and_then(|c| c.load().ok().flatten())
                    .filter(|(mail, address)| Session::matches_offline_mailbox(mail, address))
                {
                    let mode = Mode {
                        startup_page: false,
                        access: Capabilities {
                            lists: Access::Verified,
                            threads: Access::Verified,
                            counts: Access::Untested,
                            items: Access::Untested,
                        },
                        ..Default::default()
                    };
                    (
                        Source::OfflineCache,
                        cached_mail,
                        cached_addr,
                        "Offline · Cached mailbox",
                        mode,
                    )
                } else {
                    return Err(Error::Offline);
                }
            }
            Err(err) => {
                if matches!(err, Error::Expired | Error::AccessDenied | Error::Identity) {
                    let _ = outlook_store::ProtectedCache::clear_system();
                }
                return Err(err);
            }
        }
    };
    let snapshot = |serial, mail: &Mailbox, status, mode| {
        updates.send_blocking(Update::Snapshot {
            serial,
            mail: Box::new(mail.clone()),
            address: address.clone(),
            status,
            mode,
        })
    };

    if snapshot(0, &mail, status, mode.clone()).is_err() {
        return Ok(());
    }
    if config.is_none() && !cancel.stop.load(Ordering::Acquire) {
        report(connection_description(mode.startup_page));
    }
    let mut checked = Instant::now();
    let mut verified = checked;
    let mut confirmed_recheck = false;
    let mut confirmed_text = false;
    let mut retention = retention::Retention::default();
    let mut mcp: Option<mcp::Reader> = None;
    let mut showcase_calendar = config
        .filter(|config| config.scenario == Scenario::Showcase)
        .map(|_| demo::ShowcaseCalendar::new(jiff::Zoned::now().date()));
    while !cancel.stop.load(Ordering::Acquire) {
        // At most one tool before checking the UI queue. MCP never advances
        // the selection serial and loses its cursors when consent changes.
        let read = reads.try_recv().ok();
        if let Some(backend) = hub.current().filter(|b| b.alive()) {
            if mcp
                .as_ref()
                .is_some_and(|r| !Arc::ptr_eq(&r.backend.events, &backend.events))
            {
                mcp = None;
            }
            let reader = mcp.get_or_insert_with(|| mcp::Reader::new(backend));
            reader
                .watcher
                .tick(&reader.backend, &mut source, &mail, &mode, cancel)?;
            if let Some(read) = read {
                reader.dispatch(read, &mut source, &mail, &mode, cancel)?;
            }
        } else {
            mcp = None;
        }
        let mut request = match commands.recv_timeout(Duration::from_millis(100)) {
            Ok(request) => request,
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                if let Source::Browser(session) = &mut source {
                    if checked.elapsed() >= Duration::from_secs(3) {
                        session.check()?;
                        checked = Instant::now();
                    }
                    if verified.elapsed() >= Duration::from_secs(120) {
                        session.verify()?;
                        verified = Instant::now();
                        if !confirmed_recheck && !cancel.stop.load(Ordering::Acquire) {
                            report("Automatic mailbox identity check passed");
                            confirmed_recheck = true;
                        }
                    }
                }
                continue;
            }
        };
        let id = request.serial;
        if !cancel.current(id) {
            continue;
        }
        let scenario = config.map(|c| c.scenario);
        if scenario == Some(Scenario::Slow) && !cancel.pause(id, 100) {
            continue;
        }
        // A write is dispatched at most once. Only reconciliation reads
        // may enter the retry loop below, even after an ambiguous result.
        if let Action::Calendar(command) = &request.action {
            let result = match &mut source {
                Source::Browser(session) => match session.calendar(command) {
                    Ok(res) => res,
                    Err(Error::Offline) => {
                        let _ = updates
                            .send_blocking(Update::Stale(id, "Offline · Could not reach calendar"));
                        continue;
                    }
                    Err(Error::WriteUnconfirmed | Error::Checkpoint | Error::Protocol) => {
                        let _ = updates.send_blocking(Update::Stale(
                            id,
                            "Calendar request could not be confirmed",
                        ));
                        continue;
                    }
                    Err(err) => return Err(err),
                },
                Source::OfflineCache => {
                    let _ =
                        updates.send_blocking(Update::Stale(id, "Calendar unavailable offline"));
                    continue;
                }
                Source::Synthetic(_) if let Some(calendar) = &mut showcase_calendar => {
                    let Some(result) = calendar.apply(command) else {
                        let _ = updates
                            .send_blocking(Update::Stale(id, "Invalid demo calendar request"));
                        continue;
                    };
                    result
                }
                Source::Synthetic(_) => match &**command {
                    outlook_web::CalendarCommand::LoadRange { .. } => {
                        outlook_web::CalendarResult::Loaded {
                            folders: vec![outlook_core::calendar::CalendarFolder {
                                id: "demo-cal".parse().unwrap(),
                                name: "Calendar".into(),
                            }],
                            events: vec![outlook_core::calendar::CalendarEvent {
                                id: "demo-ev-1".parse().unwrap(),
                                folder_id: "demo-cal".parse().unwrap(),
                                subject: "Design sync (demo)".into(),
                                start: "2026-12-21T10:00:00Z".into(),
                                end: "2026-12-21T10:30:00Z".into(),
                                all_day: false,
                                cancelled: false,
                                is_meeting: true,
                                is_organizer: false,
                                response: outlook_core::calendar::EventResponse::NoResponseReceived,
                                location: Some("Studio Room".into()),
                                organizer: Some("Sam Rivera".into()),
                                preview: "Synthetic demo meeting".into(),
                            }],
                        }
                    }
                    outlook_web::CalendarCommand::Respond { .. } => {
                        outlook_web::CalendarResult::Responded
                    }
                    outlook_web::CalendarCommand::Create(_) => {
                        outlook_web::CalendarResult::Created("demo-ev-new".parse().unwrap())
                    }
                },
            };
            let _ = updates.send_blocking(Update::Calendar(id, Box::new(result)));
            continue;
        }
        if let Action::Transfer(task) = &request.action {
            let Source::Browser(session) = &mut source else {
                let _ = updates.send_blocking(Update::Stale(id, "Files unavailable offline"));
                continue;
            };
            if !mode.permits(&request.action) || !mail.select_folder(&request.folder) {
                return Err(Error::Identity);
            }
            let result = session.transfer(&mail, task, || {
                !cancel.current(id) || cancel.cancel_file.load(Ordering::Acquire)
            })?;
            invalidate_file(&mut mail, &mode, task);
            let _ = updates.send_blocking(Update::Transfer(id, result));
            continue;
        }
        if let Action::Draft(command) = &request.action {
            let Source::Browser(session) = &mut source else {
                let _ =
                    updates.send_blocking(Update::Stale(id, "Mailbox drafts unavailable offline"));
                continue;
            };
            if !mode.permits(&request.action) || !mail.select_folder(&request.folder) {
                return Err(Error::Identity);
            }
            let result = session.compose(&mail, command)?;
            invalidate_draft(&mut mail, &mode, command, &result);
            let _ = updates.send_blocking(Update::Draft(id, Box::new(result)));
            continue;
        }
        let mut written = None;
        let mut uncertain = false;
        if let Action::Write(change) = &request.action {
            let Source::Browser(session) = &mut source else {
                let _ = updates.send_blocking(Update::Stale(id, "Changes unavailable offline"));
                continue;
            };
            if !mode.permits(&request.action) || !mail.select_folder(&request.folder) {
                return Err(Error::Identity);
            }
            match change.dispatch(session, &mail) {
                Ok(()) => {}
                Err(Error::WriteUnconfirmed) => uncertain = true,
                Err(
                    Error::Checkpoint
                    | Error::Protocol
                    | Error::ReadUnavailable
                    | Error::Offline
                    | Error::Http(_),
                ) => {
                    let _ = updates.send_blocking(Update::Limited(
                        id,
                        session.capabilities(),
                        "Message could not be updated. Refresh and try again.",
                    ));
                    continue;
                }
                Err(e) => return Err(e),
            }
            written = Some(change.clone());
            request.action = change.invalidate(&mut mail);
        }
        for attempt in 0..3 {
            if !cancel.current(id) {
                break;
            }
            let mut candidate = mail.clone();
            let mut staged = mode.clone();
            let result = match scenario {
                Some(Scenario::Network | Scenario::Offline) => Err(Error::Offline),
                _ => source
                    .apply(&mut candidate, &mut staged, &request, cancel)
                    .and_then(|status| match &written {
                        Some(change) if cancel.current(id) => change
                            .reconcile(&mut candidate, &mut source)
                            .map(|message| {
                                if uncertain {
                                    "Could not confirm every change. Check the refreshed mailbox."
                                } else {
                                    message
                                }
                            }),
                        _ => Ok(status),
                    }),
            };
            if let Source::Browser(session) = &source {
                staged.access = session.capabilities();
            }
            let status = match result {
                Err(Error::Cancelled) => break,
                Err(Error::ReadUnavailable) => {
                    mode.access = staged.access;
                    let status = match request.action {
                        Action::OpenInbox => "Only the latest Inbox messages are available",
                        Action::Message(..) | Action::Retry(..) => "Item bodies unavailable",
                        _ => "Conversation read unavailable",
                    };
                    if config.is_none() {
                        report(status);
                    }
                    let _ = updates.send_blocking(Update::Limited(id, mode.access, status));
                    break;
                }
                Err(Error::Offline) if scenario != Some(Scenario::Offline) && attempt < 2 => {
                    if !cancel.pause(id, 10 << attempt) {
                        break;
                    }
                    continue;
                }
                Err(Error::Protocol) if config.is_none() => {
                    // Don't install unrecognized service results. A separate
                    // verified startup is required to retain the old view.
                    let status = match request.action {
                        Action::OpenInbox => "Only the latest Inbox messages are available",
                        Action::More => "Could not load more messages",
                        Action::Refresh(_) => "Refresh incomplete · Showing last sync",
                        _ => "Could not open this message",
                    };
                    report(status);
                    if let Source::Browser(session) = &mut source {
                        session.verify()?;
                    }
                    let _ = updates.send_blocking(Update::Stale(id, status));
                    break;
                }
                Err(Error::Checkpoint) => {
                    // A shifted boundary during a staged refresh must not
                    // publish an incomplete prefix or discard the old view.
                    let _ =
                        updates.send_blocking(Update::Stale(id, "View changed · F5 to refresh"));
                    break;
                }
                Err(Error::Http(429)) => {
                    let _ = updates.send_blocking(Update::Stale(id, "Rate limited · Retry later"));
                    break;
                }
                Err(Error::Offline) => {
                    let _ = updates.send_blocking(Update::Stale(id, "Offline · Showing last sync"));
                    break;
                }
                other => other?,
            };
            verified = Instant::now();
            if !cancel.current(id) {
                break;
            }
            if scenario == Some(Scenario::Interrupted) {
                let _ = updates.send_blocking(Update::Stale(id, "Interrupted · Last snapshot"));
                break;
            }
            if let Source::Synthetic(provider) = &mut source
                && !matches!(scenario, Some(Scenario::Previews | Scenario::Guarded))
                && provider.save(&candidate).is_err()
            {
                let _ =
                    updates.send_blocking(Update::Stale(id, "Storage error · Showing last sync"));
                break;
            }
            if config.is_none() {
                retention.apply(&mut candidate, &request.action);
            }
            let refreshed = candidate.synced_at != mail.synced_at;
            mail = candidate;
            if refreshed
                && matches!(source, Source::Browser(_))
                && matches!(request.action, Action::Refresh(_))
                && let Some(reader) = &mut mcp
            {
                reader.watcher.refreshed(&mail, &staged);
            }
            if let Some(cache) = protected_cache.as_mut()
                && matches!(source, Source::Browser(_))
            {
                let _ = cache.save(&mail, &address);
            }
            if config.is_none() {
                report_changes(mode.access, staged.access);
                if !confirmed_text
                    && (mail.threads().any(|(_, t)| !t.cached_bodies().is_empty())
                        || staged
                            .messages
                            .values()
                            .any(|m| matches!(m, InboxMessage::Open(_))))
                {
                    report("Plain text body received");
                    confirmed_text = true;
                }
            }
            mode = staged;
            if snapshot(id, &mail, status, mode.clone()).is_err() {
                return Ok(());
            }
            if config.is_none()
                && matches!(request.action, Action::Refresh(_))
                && refreshed
                && cancel.current(id)
            {
                report("Mailbox refresh completed");
            }
            break;
        }
    }
    Ok(())
}

#[derive(Default)]
pub struct Model {
    pub mail: Option<Mailbox>,
    pub state: Option<State>,
    pub address: String,
    pub generation: u64,
    pub serial: u64,
    pub pending: Option<Action>,
    pub status: &'static str,
    pub mode: Mode,
}

impl Model {
    pub fn reset(&mut self, state: State) {
        *self = Self {
            state: Some(state),
            generation: self.generation + 1,
            ..Default::default()
        };
    }

    pub fn apply(&mut self, generation: u64, update: Update) {
        if self.generation != generation {
            return;
        }
        match update {
            Update::SigningIn => self.status = "Complete sign-in in the Microsoft window.",
            Update::Failed(error) => self.reset(State::Failed(error)),
            Update::Unavailable(reason) => {
                self.reset(State::SignedOut);
                self.status = match reason {
                    Failure::Storage => "Could not open the demo database.",
                    Failure::Empty => "No saved mail. Run --demo-persistent first.",
                };
            }
            Update::Snapshot {
                serial,
                mail,
                address,
                status,
                mode,
            } if self.serial == serial => {
                self.mail = Some(*mail);
                self.address = address;
                self.status = status;
                self.mode = mode;
                self.pending = None;
                self.state = Some(State::Connected);
            }
            Update::Stale(serial, status) if self.serial == serial => {
                self.status = match (self.pending.take(), self.mail.as_mut()) {
                    (Some(Action::Write(change)), Some(mail)) => {
                        change.invalidate(mail);
                        "Change unconfirmed. Refresh to check before trying again."
                    }
                    _ => status,
                };
            }
            Update::Limited(serial, access, status) => {
                // A refusal applies to the whole session, even after navigation.
                // Do not change the selected folder or replace its rows.
                self.mode.access = access;
                if self.serial == serial {
                    self.pending = None;
                    self.status = status;
                }
            }
            _ => (),
        }
    }
}

// Only fixed, human-readable states go to the terminal. No browser
// errors, URLs, account strings or mailbox contents belong in diagnostics.
fn connection_description(previews_only: bool) -> &'static str {
    if previews_only {
        "Connected · Inbox loaded"
    } else {
        "Connected · Independent Inbox read"
    }
}

fn report_changes(old: Capabilities, new: Capabilities) {
    for (before, after, yes, no) in [
        (
            old.lists,
            new.lists,
            "Independent Inbox read",
            "Independent Inbox unavailable",
        ),
        (
            old.threads,
            new.threads,
            "Conversation read verified",
            "Conversation read unavailable",
        ),
        (
            old.items,
            new.items,
            "Item body read verified",
            "Item bodies unavailable",
        ),
        (
            old.counts,
            new.counts,
            "Folder counts read verified",
            "Using startup counts",
        ),
    ] {
        if before != after {
            match after {
                Access::Verified => report(yes),
                Access::Unavailable => report(no),
                Access::Untested => (),
            }
        }
    }
}

fn report(message: &'static str) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout().lock(), "Rusty Outlook · {message}");
}

pub fn description(state: State) -> &'static str {
    match state {
        State::SignedOut => "Signed out of Rusty Outlook on this device.",
        State::AwaitingInteraction => "Opening your mailbox…",
        State::Connected => "Connected",
        State::Failed(error) => match error {
            Error::LoginTimeout => "Microsoft sign-in timed out. Your profile has been kept.",
            Error::BootstrapTimeout => {
                "Outlook did not finish opening the mailbox. Try reconnecting."
            }
            Error::InteractionRequired => "Sign in with Microsoft to open your mailbox.",
            Error::WriteUnconfirmed => "Could not confirm the change. Refresh to check its status.",
            Error::ReadUnavailable => "This read is unavailable in the current session.",
            Error::RecheckFailed => "Mailbox verification could not finish. Reconnect when online.",
            Error::Cancelled => "Read cancelled.",
            Error::Offline => {
                "Outlook is offline or temporarily unavailable. Check your connection and retry."
            }
            Error::Expired => {
                "The browser session expired or Outlook did not authorize these reads. Sign in again."
            }
            Error::AccessDenied => "Access denied. Check your organization’s account policy.",
            Error::Identity => {
                "The primary account or mailbox could not be verified. No mail is displayed."
            }
            Error::Http(429) => "Outlook is rate limiting requests. Try again later.",
            Error::LoginDestination => "Sign-in stopped at an unsupported login destination.",
            Error::OutlookDestination => "Sign-in returned to an unsupported Outlook page.",
            Error::ExtraPage => "Sign-in opened a second browser page. The managed session closed.",
            Error::StartupUnauthorized => "Outlook declined access to this mailbox.",
            Error::StartupExpired => "The Outlook session expired. Sign in again.",
            Error::StartupRedirect => "Outlook redirected the mailbox startup request.",
            Error::InboxUnauthorized => {
                "Outlook accepted startup but did not authorize the Inbox check."
            }
            Error::StartupResponse => {
                "Outlook returned unexpected startup data. Mailbox access stopped."
            }
            Error::InboxResponse => {
                "Outlook returned an unexpected Inbox or account verification response."
            }
            Error::Http(_) => "Outlook returned an unexpected HTTP status.",
            Error::Checkpoint | Error::Protocol => {
                "Outlook returned an unsupported response. Mailbox access stopped."
            }
            Error::Browser => {
                "The managed browser closed or could not start. Check your Chrome or Chromium installation."
            }
            Error::Profile => {
                "The private profile is busy or unsafe to use. Close any other Rusty Outlook instance."
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(name: &str) -> (Worker, async_channel::Receiver<Update>, Model) {
        let (worker, updates) = Worker::start(Some(Config::parse(false, name).unwrap()), false);
        let mut model = Model::default();
        model.apply(0, updates.recv_blocking().unwrap());
        (worker, updates, model)
    }

    #[test]
    fn failed_reconciliation_retains_the_source_view_but_drops_stale_destination_data() {
        let mail = demo::mailbox(false);
        let destination: FolderId = "archive".parse().unwrap();
        let conversation = mail.active_folder().unwrap().rows()[0].id.clone();
        let mut model = Model {
            mail: Some(mail),
            pending: Some(Action::Write(Mutation::Move(
                outlook_web::MoveConversation {
                    conversation: conversation.clone(),
                    destination: destination.clone(),
                    role: outlook_web::FolderRole::Archive,
                },
            ))),
            ..Default::default()
        };
        model.apply(0, Update::Stale(0, "Offline"));
        assert!(model.status.contains("unconfirmed"));
        assert!(model.pending.is_none());
        let mail = model.mail.unwrap();
        assert!(
            mail.active_folder()
                .unwrap()
                .index_of(&conversation)
                .is_some()
        );
        assert!(mail.thread(&conversation).is_none());
        assert!(mail.folder(&destination).unwrap().rows().is_empty());
    }

    #[test]
    fn late_delivery_after_sign_out_or_folder_switch_is_ignored() {
        let (worker, updates, mut model) = start("");
        let request = worker.request("inbox".parse().unwrap(), Action::Refresh(None));
        let late = updates.recv_blocking().unwrap();
        model
            .mail
            .as_mut()
            .unwrap()
            .select_folder(&"studio".parse().unwrap());
        model.serial = worker.invalidate();
        assert!(model.serial > request);
        model.apply(0, late);
        assert_eq!(
            model
                .mail
                .as_ref()
                .unwrap()
                .active_folder()
                .unwrap()
                .id
                .as_str(),
            "studio"
        );
        model.reset(State::SignedOut);
        model.apply(
            0,
            Update::Snapshot {
                serial: 0,
                mail: Box::new(demo::mailbox(false)),
                address: "stale".into(),
                status: "late",
                mode: Mode::default(),
            },
        );
        assert!(model.mail.is_none());
        assert!(model.address.is_empty());
    }

    #[test]
    fn connection_message_distinguishes_the_two_inbox_paths() {
        for (scenario, expected) in [
            ("previews", "Connected · Inbox loaded"),
            ("", "Connected · Independent Inbox read"),
        ] {
            let (_worker, _updates, model) = start(scenario);
            assert_eq!(connection_description(model.mode.startup_page), expected);
        }
    }

    #[test]
    fn preview_only_refresh_keeps_the_inbox_and_clears_capability_on_logout() {
        let (worker, updates, mut model) = start("previews");
        assert!(model.mode.startup_page);
        let folder: FolderId = "inbox".parse().unwrap();
        model.serial = worker.request(folder.clone(), Action::Refresh(None));
        model.apply(0, updates.recv_blocking().unwrap());
        assert!(model.mode.startup_page);
        assert_eq!(
            model.mail.as_ref().unwrap().active_folder().unwrap().id,
            folder
        );
        model.reset(State::SignedOut);
        assert!(!model.mode.startup_page);
        assert!(model.mail.is_none());
    }

    #[test]
    fn partial_retry_and_refresh_preserve_unread_and_other_items() {
        let (worker, updates, mut model) = start("partial");
        let id: ConversationId = "proof".parse().unwrap();
        assert_eq!(
            model
                .mail
                .as_ref()
                .unwrap()
                .thread(&id)
                .unwrap()
                .failed()
                .len(),
            1
        );
        for action in [
            Action::Retry(id.clone(), "p2".parse().unwrap()),
            Action::Refresh(Some(id.clone())),
        ] {
            model.serial = worker.request("inbox".parse().unwrap(), action);
            model.apply(0, updates.recv_blocking().unwrap());
            let mail = model.mail.as_ref().unwrap();
            assert_eq!(mail.active_folder().unwrap().unread, Some(3));
            assert!(
                mail.active_folder().unwrap().rows()[2]
                    .unread
                    .is_unread_in_folder()
            );
            assert_eq!(mail.thread(&id).unwrap().items().len(), 2);
            assert!(mail.thread(&id).unwrap().failed().is_empty());
        }
    }

    #[test]
    fn interruption_offline_and_exhausted_retries_keep_last_success() {
        for scenario in ["interrupted", "network", "offline"] {
            let (worker, updates, mut model) = start(scenario);
            let synced = model.mail.as_ref().unwrap().synced_at;
            model.serial = worker.request("inbox".parse().unwrap(), Action::Refresh(None));
            let update = updates.recv_blocking().unwrap();
            assert!(matches!(update, Update::Stale(..)));
            model.apply(0, update);
            assert_eq!(model.mail.unwrap().synced_at, synced);
        }
    }

    #[test]
    fn two_continuations_and_a_refresh_preserve_the_loaded_prefix() {
        let (worker, updates, mut model) = start("");
        let folder: FolderId = "archive".parse().unwrap();
        for (action, size) in [
            (Action::More, 80),
            (Action::More, 101),
            (Action::Refresh(Some("archive-100".parse().unwrap())), 101),
        ] {
            model.serial = worker.request(folder.clone(), action);
            model.apply(0, updates.recv_blocking().unwrap());
            let rows = model.mail.as_ref().unwrap().active_folder().unwrap().rows();
            assert_eq!(rows.len(), size);
            assert_eq!(
                rows.last().unwrap().id.as_str(),
                format!("archive-{}", size - 1)
            );
        }
    }

    #[test]
    fn slow_work_is_cancellable_and_denial_never_publishes_mail() {
        let (worker, _updates, _model) = start("slow");
        worker.request("inbox".parse().unwrap(), Action::Refresh(None));
        thread::sleep(Duration::from_millis(50));
        let start_time = Instant::now();
        drop(worker);
        assert!(start_time.elapsed() < Duration::from_secs(2));
        for (scenario, reason) in [
            ("expired", Error::Expired),
            ("unauthorized", Error::StartupUnauthorized),
            ("denied", Error::AccessDenied),
        ] {
            let (_, _, model) = start(scenario);
            assert_eq!(model.state, Some(State::Failed(reason)));
            assert!(model.mail.is_none());
        }
    }

    #[test]
    fn explicit_inbox_item_does_not_create_a_thread_or_survive_page_replacement() {
        let (worker, updates, mut model) = start("guarded");
        let id: ConversationId = "lunch".parse().unwrap();
        let action = Action::Message(id.clone(), "l1".parse().unwrap());
        assert!(
            !model
                .mode
                .permits(&Action::Message(id.clone(), "l3".parse().unwrap()))
        );
        let send = |model: &mut Model, action| {
            assert!(model.mode.permits(&action));
            model.serial = worker.request("inbox".parse().unwrap(), action);
            model.apply(0, updates.recv_blocking().unwrap());
        };
        send(&mut model, action.clone());
        let InboxMessage::Open(item) = &model.mode.messages[&id] else {
            panic!()
        };
        assert_eq!(item.id.as_str(), "l1");
        assert_eq!(model.mode.access.items, Access::Verified);
        assert_eq!(model.mode.access.threads, Access::Untested);
        assert!(!model.mode.permits(&action));
        let mail = model.mail.as_ref().unwrap();
        assert!(mail.thread(&id).is_none());
        assert_eq!(mail.active_folder().unwrap().unread, Some(3));
        send(&mut model, Action::Refresh(Some(id.clone())));
        assert!(model.mode.permits(&action));
        assert!(model.mail.as_ref().unwrap().thread(&id).is_none());
        send(&mut model, action.clone());
        send(&mut model, Action::OpenInbox);
        assert!(model.mode.messages.is_empty());
        assert!(!model.mode.permits(&action));
    }

    #[test]
    fn refused_item_keeps_the_preview_and_cannot_repeat_after_refresh() {
        let (worker, updates, mut model) = start("previews");
        let id: ConversationId = "lunch".parse().unwrap();
        let action = Action::Message(id.clone(), "l1".parse().unwrap());
        let before = model
            .mail
            .as_ref()
            .unwrap()
            .active_folder()
            .unwrap()
            .rows()
            .to_vec();
        for request in [
            Action::Thread(id.clone()),
            action.clone(),
            Action::Refresh(Some(id)),
        ] {
            assert!(model.mode.permits(&request));
            model.serial = worker.request("inbox".parse().unwrap(), request);
            model.apply(0, updates.recv_blocking().unwrap());
            let mail = model.mail.as_ref().unwrap();
            assert_eq!(mail.active_folder().unwrap().rows(), before);
            assert!(mail.threads().next().is_none());
        }
        assert_eq!(model.mode.access.items, Access::Unavailable);
        assert!(!model.mode.permits(&action));
        model.reset(State::SignedOut);
        assert!(model.mode.messages.is_empty());
    }

    #[test]
    fn startup_checks_are_independent_and_do_not_import_the_all_cursor() {
        for scenario in ["guarded", "previews"] {
            let (worker, updates, mut model) = start(scenario);
            let id: ConversationId = "design".parse().unwrap();
            let mail = model.mail.as_ref().unwrap();
            assert!(mail.next_page().is_none());
            assert!(mail.thread(&id).is_none());
            assert!(!model.mode.permits(&Action::More));
            let success = scenario == "guarded";
            let expected = if success {
                Access::Verified
            } else {
                Access::Unavailable
            };
            for action in [
                Action::Thread(id.clone()),
                Action::Refresh(Some(id.clone())),
                Action::OpenInbox,
            ] {
                assert!(model.mode.permits(&action));
                if action == Action::OpenInbox {
                    assert_eq!(model.mode.access.threads, expected);
                    assert_eq!(model.mode.access.lists, Access::Untested);
                }
                model.serial = worker.request("inbox".parse().unwrap(), action);
                model.apply(0, updates.recv_blocking().unwrap());
                let mail = model.mail.as_ref().unwrap();
                assert_eq!(mail.thread(&id).is_some(), success);
                assert_eq!(mail.active_folder().unwrap().unread, Some(3));
            }
            assert_eq!(model.mode.access.lists, expected);
            assert_eq!(model.mode.startup_page, !success);
            assert!(!model.mode.permits(&Action::OpenInbox));
            assert_eq!(model.mode.permits(&Action::Thread(id)), success);
            assert_eq!(
                model
                    .mail
                    .as_ref()
                    .unwrap()
                    .active_folder()
                    .unwrap()
                    .rows()
                    .len(),
                6
            );
        }
    }

    #[test]
    fn late_limit_cannot_restore_old_folder_or_finish_a_new_request() {
        let (_worker, _updates, mut model) = start("");
        model
            .mail
            .as_mut()
            .unwrap()
            .select_folder(&"sent".parse().unwrap());
        model.serial = 2;
        model.pending = Some(Action::Refresh(None));
        let mut access = model.mode.access;
        access.items = Access::Unavailable;
        model.apply(0, Update::Limited(1, access, "Item bodies unavailable"));
        assert_eq!(
            model
                .mail
                .as_ref()
                .unwrap()
                .active_folder()
                .unwrap()
                .id
                .as_str(),
            "sent"
        );
        assert_eq!(model.pending, Some(Action::Refresh(None)));
        assert_eq!(model.mode.access.items, Access::Unavailable);
        model.apply(0, Update::Failed(Error::Expired));
        assert!(model.mail.is_none());
        assert_eq!(model.mode.access, Capabilities::default());
    }

    #[test]
    fn selection_pushed_past_loaded_boundary_gets_one_extra_page() {
        let mut source =
            Source::Synthetic(Provider::open(Config::parse(false, "").unwrap()).unwrap());
        let mut mail = demo::mailbox(false);
        let folder = "archive".parse().unwrap();
        mail.select_folder(&folder);
        let mut old = mail.active_folder().unwrap().rows().to_vec();
        let selected: ConversationId = "archive-40".parse().unwrap();
        old.last_mut().unwrap().id = selected.clone();
        mail.replace_page(old, Some(Position::Offset(40)));
        let request = Request {
            serial: 0,
            folder,
            action: Action::Refresh(Some(selected.clone())),
        };
        source
            .apply(
                &mut mail,
                &mut Mode::default(),
                &request,
                &Cancellation::default(),
            )
            .unwrap();
        let folder = mail.active_folder().unwrap();
        assert_eq!(folder.index_of(&selected), Some(40));
        assert_eq!(folder.rows().len(), 80);
    }
}

#[cfg(test)]
mod draft_tests {
    use super::*;
    #[test]
    fn offline_worker_cannot_dispatch_mailbox_drafts() {
        let config = Config {
            scenario: Scenario::Ready,
            persistent: false,
            second: false,
        };
        let (worker, rx) = Worker::start(Some(config), false);
        let Update::Snapshot { mail, .. } = rx.recv_blocking().unwrap() else {
            panic!()
        };
        let id = worker.request(
            mail.active_folder().unwrap().id.clone(),
            Action::Draft(Arc::new(outlook_web::DraftCommand::Save(
                Default::default(),
                None,
            ))),
        );
        assert!(matches!(rx.recv_blocking(),Ok(Update::Stale(serial,_)) if serial==id));
    }
}
