mod actions;
mod calendar;
mod compose;
mod files;
mod instance;
mod links;
mod panes;
mod reading;
mod search;
use panes::{Divider, Panes};

use signal_hook::consts::{SIGINT, SIGTERM};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use std::{cell::Cell, collections::HashMap, process::ExitCode, rc::Rc, time::SystemTime};

use gpui::{
    App, Bounds, Context, Decorations, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    ScrollHandle, ScrollStrategy, Svg, TitlebarOptions, UniformListScrollHandle, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, rgb, size, svg, uniform_list,
};
use outlook_core::{Conversation, ConversationId, Folder, FolderId, Item, Mailbox, ReadingText};

use crate::{
    live::{self, Action, InboxMessage, Model, Mutation, Worker},
    synthetic::{Config, Scenario},
};
use outlook_web::{Access, State};

#[derive(Clone, Copy)]
struct Palette {
    ink: u32,
    muted: u32,
    border: u32,
    blue: u32,
    wash: u32,
    sidebar: u32,
    surface: u32,
    accent: u32,
}
const LIGHT: Palette = Palette {
    ink: 0x19263b,
    muted: 0x52647a,
    border: 0xdfe5ec,
    blue: 0x175bc2,
    wash: 0xe6f0ff,
    sidebar: 0xf5f7fa,
    surface: 0xffffff,
    accent: 0x187564,
};
const DARK: Palette = Palette {
    ink: 0xe7edf7,
    muted: 0xabc0d5,
    border: 0x354355,
    blue: 0x8fc0ff,
    wash: 0x203d61,
    sidebar: 0x141e2b,
    surface: 0x1a2534,
    accent: 0x75dac4,
};

pub fn run(config: Option<Config>) -> ExitCode {
    if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!(
            "A graphical session is required. The terminal demo is available without the desktop feature."
        );
        return ExitCode::FAILURE;
    }
    let instance = if config.is_none() {
        match instance::Instance::claim() {
            Ok(Some(primary)) => Some(primary),
            Ok(None) => return ExitCode::SUCCESS,
            Err(_) => None,
        }
    } else {
        None
    };
    let activation_failed = config.is_none() && instance.is_none();
    let shutdown = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM] {
        let _ = signal_hook::flag::register(signal, shutdown.clone());
    }
    let status = Rc::new(Cell::new(ExitCode::SUCCESS));
    let result = status.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            app_id: Some(
                if config.is_some() {
                    "rusty-outlook-demo"
                } else {
                    "rusty-outlook"
                }
                .into(),
            ),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1160.), px(740.)),
                cx,
            ))),
            window_min_size: Some(size(px(680.), px(480.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Rusty Outlook".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                let reader = cx.weak_entity();
                window.on_window_should_close(cx, move |_, cx| {
                    reader
                        .update(cx, |this: &mut Reader, cx| this.allow_close(cx))
                        .unwrap_or(true)
                });
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                cx.observe_window_bounds(window, |reader: &mut Reader, _, cx| {
                    if let Some(index) = reader.selected {
                        reader
                            .list_scroll
                            .scroll_to_item(index, ScrollStrategy::Nearest);
                        cx.notify();
                    }
                })
                .detach();

                let mut reader = Reader {
                    colors: if matches!(
                        window.appearance(),
                        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                    ) {
                        DARK
                    } else {
                        LIGHT
                    },
                    composer: None,
                    calendar: calendar::CalendarState::default(),
                    choosing_destination: false,
                    review_link: None,
                    auto_page: true,
                    auto_read: false,
                    auto_read_request: None,
                    batch: Vec::new(),
                    search: None,
                    panes: Panes::default(),
                    move_menu: None,
                    account_menu: false,
                    expanded: false,
                    compact: false,
                    drawer: false,
                    folder_scroll: ScrollHandle::new(),
                    model: Model::default(),
                    config,
                    positions: HashMap::new(),
                    activation_failed,
                    confirm_sign_out: false,
                    signing_out: false,
                    worker: None,
                    focus,
                    selected: Some(0),
                    list_scroll: UniformListScrollHandle::new(),
                    body_scroll: ScrollHandle::new(),
                };
                reader.connect(cx);
                if config.is_none() && !activation_failed {
                    reader.start_refresh(cx);
                }
                reader
            })
        });
        cx.spawn(async move |cx| {
            let Ok(handle) = open.await else {
                eprintln!("Could not open Rusty Outlook.");
                result.set(ExitCode::FAILURE);
                cx.update(|cx| cx.quit());
                return;
            };
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if shutdown.load(Ordering::Relaxed) {
                    let _ = handle.update(cx, |_, window, _| window.remove_window());
                    break;
                }
                if instance.as_ref().is_some_and(instance::Instance::activated) {
                    let _ = handle.update(cx, |_, window, cx| {
                        cx.activate(true);
                        window.activate_window();
                    });
                }
            }
        })
        .detach();
    });
    status.get()
}

struct Position {
    selected: Option<ConversationId>,
    list: UniformListScrollHandle,
    body: ScrollHandle,
}

struct Reader {
    review_link: Option<url::Url>,
    composer: Option<Box<compose::Composer>>,
    calendar: calendar::CalendarState,
    choosing_destination: bool,
    auto_page: bool,
    auto_read: bool,
    auto_read_request: Option<u64>,
    batch: Vec<ConversationId>,
    search: Option<search::Search>,
    panes: Panes,
    move_menu: Option<actions::MoveMenu>,
    account_menu: bool,
    expanded: bool,
    colors: Palette,
    compact: bool,
    drawer: bool,
    folder_scroll: ScrollHandle,
    activation_failed: bool,
    confirm_sign_out: bool,
    signing_out: bool,
    config: Option<Config>,
    positions: HashMap<FolderId, Position>,
    model: Model,
    worker: Option<Worker>,
    focus: FocusHandle,
    selected: Option<usize>,
    list_scroll: UniformListScrollHandle,
    body_scroll: ScrollHandle,
}

impl Reader {
    fn start_refresh(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(90))
                    .await;
                if this
                    .update(cx, |reader, cx| {
                        if reader.model.pending.is_some() || reader.signing_out {
                            return;
                        }
                        // A timer may refresh an existing mailbox, never
                        // replace its browser or initiate another sign-in.
                        if reader.model.state == Some(State::Connected) {
                            reader.refresh(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn needs_sign_in(&self) -> bool {
        matches!(
            self.model.state,
            Some(
                State::SignedOut
                    | State::Failed(
                        outlook_web::Error::InteractionRequired
                            | outlook_web::Error::Expired
                            | outlook_web::Error::LoginTimeout
                            | outlook_web::Error::StartupExpired
                    )
            )
        )
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        if self.activation_failed {
            self.model.status = "Could not reach the desktop session. Close any other Rusty Outlook window and reopen the app.";
            return;
        }
        if self.signing_out {
            return;
        }
        if matches!(self.model.state, Some(State::Failed(_)))
            && let Some(config) = &mut self.config
        {
            config.scenario = Scenario::Ready;
        }
        self.expanded = false;
        self.review_link = None;
        self.composer = None;
        self.calendar = calendar::CalendarState::default();
        self.choosing_destination = false;
        self.auto_read = false;
        self.auto_read_request = None;
        self.move_menu = None;
        self.worker = None;
        self.account_menu = false;
        self.auto_page = true;
        self.positions.clear();
        self.batch.clear();
        self.search = None;
        self.folder_scroll = ScrollHandle::new();
        let interactive = self.needs_sign_in();
        self.model.reset(State::AwaitingInteraction);
        self.selected = None;
        self.list_scroll = UniformListScrollHandle::new();
        self.body_scroll = ScrollHandle::new();
        let generation = self.model.generation;
        let (worker, updates) = Worker::start(self.config, interactive);
        self.worker = Some(worker);
        cx.spawn(async move |this, cx| {
            while let Ok(update) = updates.recv().await {
                if this
                    .update(cx, |reader, cx| {
                        if reader.model.generation != generation {
                            return;
                        }
                        if let live::Update::Transfer(id,result)=update{
                            if id==reader.model.serial { reader.finish_transfer(result,cx); }
                            return;
                        }
                        if let live::Update::Draft(id, result) = update {
                            if id == reader.model.serial {
                                reader.finish_draft(*result, cx);
                            }
                            return;
                        }
                        if let live::Update::Calendar(id, result) = update {
                            if id == reader.model.serial {
                                reader.finish_calendar(*result, cx);
                            }
                            return;
                        }
                        let sending = matches!(
                            reader.model.pending.as_ref(),
                            Some(Action::Draft(cmd))
                                if matches!(cmd.as_ref(), outlook_web::DraftCommand::Send(..))
                        );
                        let first = reader.model.mail.is_none();
                        let writing = reader.writing();
                        let selected = reader.selected_id();
                        let just_opened = matches!(reader.model.pending, Some(Action::Thread(_)))
                            && matches!(&update, live::Update::Snapshot{serial,..} if *serial == reader.model.serial);
                        let opening = reader.model.pending == Some(Action::OpenInbox);
                        let rejected_thread =
                            matches!(reader.model.pending, Some(Action::Thread(_)))
                                && matches!(update, live::Update::Limited(..));
                        if matches!(update, live::Update::Stale(id, _) if id == reader.model.serial)
                        {
                            reader.auto_page = false;
                        }
                        reader.model.apply(generation, update);
                        if reader.model.mail.is_some() {
                            reader.update_search();
                            if writing && reader.model.pending.is_none() {
                                reader.batch.clear();
                            } else if let Some(folder)=reader.model.mail.as_ref().and_then(Mailbox::active_folder) {
                                reader.batch.retain(|id| folder.index_of(id).is_some());
                            }
                            if first && reader.config.is_some() {
                                if reader
                                    .config
                                    .is_some_and(|c| c.scenario == Scenario::Partial)
                                {
                                    reader.select_row(2, cx);
                                } else {
                                    reader.select_row(0, cx);
                                }
                                if reader.config.is_some_and(|c| {
                                    matches!(
                                        c.scenario,
                                        Scenario::Slow | Scenario::Network | Scenario::Interrupted
                                    )
                                }) {
                                    reader.refresh(cx);
                                }
                            } else {
                                reader.restore_selection(selected);
                            }
                            if just_opened && reader.auto_read_request.take() == Some(reader.model.serial) {
                                reader.auto_mark(cx);
                            }
                            if first && reader.model.mode.startup_page {
                                reader.request(Action::OpenInbox, cx);
                            } else if (opening || rejected_thread) && reader.model.pending.is_none()
                            {
                                reader.load_selected(cx);
                            }
                            if reader.move_menu.as_ref().is_some_and(|m| Some(&m.conversation) != reader.selected_id().as_ref()) {
                                reader.move_menu = None;
                            }
                        } else {
                            reader.review_link = None;
                            if sending {reader.model.status="Delivery uncertain. Check Sent Items before sending again.";}
                            reader.composer = None;
                            reader.move_menu = None;
                            reader.account_menu = false;
                            reader.search = None;
                            reader.batch.clear();
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn cancel_connect(&mut self, cx: &mut Context<Self>) {
        if self.model.state != Some(State::AwaitingInteraction) {
            return;
        }
        self.model.reset(State::SignedOut);
        self.model.status = "Connection cancelled. The browser profile has been kept.";
        self.worker = None;
        cx.notify();
    }

    fn sign_out(&mut self, cx: &mut Context<Self>) {
        if self.writing() {
            return;
        }
        if self.signing_out || self.config.is_some() {
            return;
        }
        self.account_menu = false;
        self.confirm_sign_out = false;
        self.signing_out = true;
        self.model.reset(State::SignedOut);
        self.selected = None;
        self.positions.clear();
        self.batch.clear();
        self.move_menu = None;
        self.search = None;
        self.review_link = None;
        self.composer = None;
        self.calendar = calendar::CalendarState::default();
        self.choosing_destination = false;
        self.auto_read = false;
        self.auto_read_request = None;
        self.folder_scroll = ScrollHandle::new();
        let worker = self.worker.take();
        let cleanup = cx.background_spawn(async move {
            drop(worker);
            outlook_store::ProtectedCache::clear_system();
            outlook_web::sign_out()
        });
        cx.spawn(async move |this, cx| {
            let result = cleanup.await;
            let _ = this.update(cx, |this, cx| {
                this.signing_out = false;
                if let Err(error) = result {
                    this.model.reset(State::Failed(error));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn switch_demo(&mut self, cx: &mut Context<Self>) {
        if let Some(config) = &mut self.config {
            config.second = !config.second;
            config.scenario = Scenario::Ready;
            self.connect(cx);
        }
    }

    fn selected_id(&self) -> Option<ConversationId> {
        Some(
            self.model
                .mail
                .as_ref()?
                .active_folder()?
                .rows()
                .get(self.selected?)?
                .id
                .clone(),
        )
    }

    fn restore_selection(&mut self, id: Option<ConversationId>) {
        self.selected = id.and_then(|id| self.folder().index_of(&id));
    }

    fn mail(&self) -> &Mailbox {
        self.model
            .mail
            .as_ref()
            .expect("mailbox panes require a verified Inbox or demo")
    }

    fn folder(&self) -> &Folder {
        self.mail()
            .active_folder()
            .expect("mailbox opens with Inbox selected")
    }

    fn request(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.writing() || !self.model.mode.permits(&action) {
            return;
        }
        if self.model.pending.as_ref() == Some(&action) {
            return;
        }
        if let Some(worker) = &self.worker {
            self.model.serial = worker.request(self.folder().id.clone(), action.clone());
            self.model.pending = Some(action);
            cx.notify();
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.writing() {
            return;
        }
        if let Some(worker) = &self.worker
            && self.model.pending.take().is_some()
        {
            self.model.serial = worker.invalidate();
            self.model.status = "Cancelled · Last sync";
            cx.notify();
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.auto_page = true;
        if self.model.mode.permits(&Action::OpenInbox) {
            self.request(Action::OpenInbox, cx);
        } else {
            self.request(Action::Refresh(self.selected_id()), cx);
        }
    }

    fn more(&mut self, cx: &mut Context<Self>) {
        if self.mail().next_page().is_some() {
            self.request(Action::More, cx);
        }
    }

    fn select_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.writing() {
            return;
        }
        if self.model.mode.startup_page {
            return;
        }
        self.drawer = false;
        self.review_link = None;
        self.batch.clear();
        self.search = None;
        self.move_menu = None;
        self.auto_page = true;
        cx.notify();
        let Some(folder) = self.mail().folders().get(index) else {
            return;
        };
        let id = folder.id.clone();
        if self.folder().id == id {
            return;
        }
        self.cancel(cx);
        self.expanded = false;
        self.positions.insert(
            self.folder().id.clone(),
            Position {
                selected: self.selected_id(),
                list: self.list_scroll.clone(),
                body: self.body_scroll.clone(),
            },
        );
        self.model.mail.as_mut().unwrap().select_folder(&id);
        self.selected = None;
        if let Some(saved) = self.positions.remove(&id) {
            self.list_scroll = saved.list;
            self.body_scroll = saved.body;
            self.restore_selection(saved.selected);
        } else {
            self.list_scroll = UniformListScrollHandle::new();
            self.body_scroll = ScrollHandle::new();
            if self.config.is_some() {
                self.select_row(0, cx);
            }
        }
        if self.folder().rows().is_empty() {
            self.more(cx);
        } else if let Some(index) = self.selected {
            self.select_row(index, cx);
        }
        cx.notify();
    }

    fn select_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.writing() {
            return;
        }
        let Some(row) = self.folder().rows().get(index) else {
            return;
        };
        let id = row.id.clone();
        self.batch.clear();
        self.review_link = None;
        let changed = self.selected != Some(index);
        if changed {
            self.move_menu = None;
            self.expanded = false;
            self.body_scroll = ScrollHandle::new();
            if matches!(
                self.model.pending,
                Some(Action::Thread(_) | Action::Message(..) | Action::Retry(..))
            ) {
                self.cancel(cx);
            }
        }
        self.selected = Some(index);
        self.list_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        if self.model.pending != Some(Action::OpenInbox) && self.mail().thread(&id).is_none() {
            self.load_selected(cx);
            if changed && self.auto_read && matches!(self.model.pending, Some(Action::Thread(_))) {
                self.auto_read_request = Some(self.model.serial);
            }
        } else if changed {
            self.auto_mark(cx);
        }
        cx.notify();
    }

    fn load_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id()
            && self.mail().thread(&id).is_none()
        {
            if self.model.mode.access.threads == Access::Unavailable {
                self.open_message(cx);
            } else {
                self.request(Action::Thread(id), cx);
            }
        }
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            let thread = self.mail().thread(&id);
            if let Some(item) = thread.and_then(|thread| thread.failed().first()) {
                self.request(Action::Retry(id, item.clone()), cx);
            } else if thread.is_none_or(|t| t.truncated) {
                self.request(Action::Thread(id), cx);
            }
        }
    }

    fn open_message(&mut self, cx: &mut Context<Self>) {
        if self.model.pending.is_none()
            && let Some(id) = self.selected_id()
            && self.mail().thread(&id).is_none()
            && let Some(InboxMessage::Available(item)) = self.model.mode.messages.get(&id)
        {
            self.request(Action::Message(id, item.clone()), cx);
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.control && key.key == "m" {
            window.minimize_window();
            return;
        }
        if key.modifiers.control && key.key == "w" {
            if self.allow_close(cx) {
                window.remove_window();
            }
            return;
        }
        if self.review_link.is_some() {
            if key.key == "escape" {
                self.review_link = None;
                cx.notify();
            }
            return;
        }
        if self.composing() {
            self.compose_key(key, cx);
            return;
        }
        if self.calendar_key(key, cx) {
            return;
        }
        if key.modifiers.control && key.key == "n" {
            self.start_mail(cx);
            return;
        }
        if key.modifiers.control && self.search.is_none() && self.model.mail.is_some() {
            use outlook_core::compose::Response;
            match (key.key.as_str(), key.modifiers.shift) {
                ("r", false) => return self.respond_to_first(Response::Reply, cx),
                ("r", true) => return self.respond_to_first(Response::ReplyAll, cx),
                ("f", true) => return self.respond_to_first(Response::Forward, cx),
                _ => {}
            }
        }
        if key.modifiers.control && key.key == "f" {
            self.toggle_search(cx);
            return;
        }
        if self.search.is_some() {
            self.search_key(key, cx);
            return;
        }
        if !event.is_held
            && key.modifiers.control
            && !key.modifiers.alt
            && !key.modifiers.shift
            && !key.modifiers.platform
            && self.model.mail.is_some()
            && matches!(key.key.as_str(), "q" | "u")
        {
            self.mark_threads(key.key == "q", cx);
            return;
        }
        if key.modifiers != Default::default() {
            return;
        }
        if self.model.mail.is_none() {
            if key.key == "escape" && self.model.state == Some(State::AwaitingInteraction) {
                self.cancel_connect(cx);
                return;
            }
            if key.key == "enter" && self.model.state != Some(State::AwaitingInteraction) {
                self.connect(cx);
            }
            return;
        }
        let folders = self.mail().folder_tree();
        let active = folders
            .iter()
            .position(|(index, _)| self.mail().folders()[*index].id == self.folder().id)
            .unwrap();
        match key.key.as_str() {
            "d" => self.theme(cx),
            "h" => self.toggle_text(cx),
            "f9" if self.compact => {
                self.drawer = !self.drawer;
                cx.notify();
            }
            "f5" => self.refresh(cx),
            "f6" => self.switch_demo(cx),
            "escape" if !self.batch.is_empty() && !self.writing() => {
                self.batch.clear();
                cx.notify();
            }
            "escape" if self.move_menu.is_some() => {
                self.move_menu = None;
                cx.notify();
            }
            "escape" if self.account_menu => {
                self.account_menu = false;
                cx.notify();
            }
            "escape" if self.drawer => {
                self.drawer = false;
                cx.notify();
            }
            "escape" => self.cancel(cx),
            "home" => self.select_row(0, cx),
            "end" => self.select_row(self.folder().rows().len().saturating_sub(1), cx),
            "enter" if self.selected.is_none() => self.select_row(0, cx),
            "enter" => self.retry(cx),
            "pageup" | "pagedown" => {
                let mut offset = self.body_scroll.offset();
                let page = self.body_scroll.bounds().size.height * 0.9;
                offset.y += if key.key == "pageup" { page } else { -page };
                self.body_scroll.set_offset(offset);
                cx.notify();
            }
            "left" if active > 0 => {
                self.select_folder(folders[active - 1].0, cx);
                self.folder_scroll.scroll_to_item(active - 1);
            }
            "right" if active + 1 < folders.len() => {
                self.select_folder(folders[active + 1].0, cx);
                self.folder_scroll.scroll_to_item(active + 1);
            }
            "up" => {
                if let Some(i) = self.selected.and_then(|i| i.checked_sub(1)) {
                    self.select_row(i, cx);
                }
            }
            "down" => {
                let next = self.selected.map_or(0, |i| i + 1);
                if next < self.folder().rows().len() {
                    self.select_row(next, cx);
                } else {
                    self.more(cx);
                }
            }
            _ => {}
        }
    }

    fn theme(&mut self, cx: &mut Context<Self>) {
        self.colors = if self.colors.surface == LIGHT.surface {
            DARK
        } else {
            LIGHT
        };
        cx.notify();
    }

    fn status(&self) -> String {
        let Some(mail) = &self.model.mail else {
            return String::new();
        };
        let status = if self.writing() {
            "Updating mailbox…"
        } else if self.model.pending.is_some() {
            "Syncing…"
        } else {
            self.model.status
        };
        let last = mail
            .synced_at
            .map(|t| format!(" · {}", local_time(t, "%H:%M")))
            .unwrap_or_default();
        format!("{} · {status}{last}", self.model.address)
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let hover = self.colors.border;
        let folders = self.mail().folder_tree().into_iter().map(|(index, depth)| {
            let folder = &self.mail().folders()[index];
            let active = folder.id == self.folder().id;
            let icon_role = match self.model.mode.roles.get(&folder.id) {
                Some(outlook_web::FolderRole::Inbox) => "inbox",
                Some(outlook_web::FolderRole::Sent) => "sent",
                Some(outlook_web::FolderRole::Archive) => "archive",
                Some(outlook_web::FolderRole::Deleted) => "deleted",
                _ if self.config.is_some() => folder.id.as_str(),
                _ => "",
            };
            let path = match icon_role {
                "inbox" => "M3 13 6 5h12l3 8v6H3z M3 13h5l2 3h4l2-3h5",
                "sent" => "M3 4 22 12 3 20l2-8z M5 12h17",
                "archive" => "M3 4h18v4H3z M5 8v12h14V8 M10 12h4",
                "deleted" => "M4 6h16 M9 6V3h6v3 M6 6l1 15h10l1-15 M10 10v7 M14 10v7",
                _ => "M3 5h7l2 2h9v12H3z",
            };
            line()
                .id(("folder", index))
                .flex_shrink_0()
                .h_10()
                .px_3()
                .gap_3()
                .rounded_md()
                .ml(px(depth.min(4) as f32 * 14.))
                .when(!self.model.mode.startup_page, |d| d.cursor_pointer())
                .when(active, |d| {
                    d.bg(rgb(self.colors.wash))
                        .text_color(rgb(self.colors.blue))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!active && !self.model.mode.startup_page, |d| {
                    d.hover(move |s| s.bg(rgb(hover)))
                })
                .when(!active && self.model.mode.startup_page, |d| {
                    d.text_color(rgb(self.colors.muted))
                })
                .child(icon(
                    path,
                    if active {
                        self.colors.blue
                    } else {
                        self.colors.muted
                    },
                ))
                .child(div().flex_1().truncate().child(folder_name(folder)))
                .when_some(folder.unread.filter(|n| *n > 0), |d, count| {
                    d.child(
                        div()
                            .rounded_full()
                            .px_2()
                            .bg(rgb(if active {
                                self.colors.surface
                            } else {
                                self.colors.wash
                            }))
                            .text_color(rgb(self.colors.blue))
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(count.to_string()),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| this.select_folder(index, cx)))
        });

        div()
            .flex()
            .flex_col()
            .w(px(self.panes.folders()))
            .flex_shrink_0()
            .bg(rgb(self.colors.sidebar))
            .border_r_1()
            .border_color(rgb(self.colors.border))
            .px_3()
            .gap_1()
            .child(
                line()
                    .h_16()
                    .px_3()
                    .text_sm()
                    .text_color(rgb(self.colors.muted))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Folders"),
            )
            .child(
                div()
                    .id("folders")
                    .track_scroll(&self.folder_scroll)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .flex_1()
                    .overflow_y_scroll()
                    .children(folders),
            )
    }

    fn conversation_row(
        &self,
        index: usize,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let hover = self.colors.sidebar;
        let row = &self.folder().rows()[index];
        let unread = row.unread.is_unread_in_folder();
        let selected = selected || (self.search.is_none() && self.batch.contains(&row.id));

        let clip = "M8 12l6-6a3 3 0 0 1 4 4L9 19a4 4 0 0 1-6-6l9-9a6 6 0 0 1 8 8l-8 8";
        div()
            .id(("row", index))
            .cursor_pointer()
            .h(px(96.))
            .border_l_3()
            .border_color(rgb(if selected {
                self.colors.blue
            } else {
                self.colors.surface
            }))
            .bg(rgb(if selected {
                self.colors.wash
            } else {
                self.colors.surface
            }))
            .when(!selected, |d| d.hover(move |s| s.bg(rgb(hover))))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .h_full()
                    .px_4()
                    .gap_1()
                    .border_b_1()
                    .border_color(rgb(self.colors.border))
                    .child(
                        line()
                            .flex_shrink_0()
                            .gap_2()
                            .when(unread, |d| {
                                d.child(
                                    div()
                                        .size_2()
                                        .flex_shrink_0()
                                        .rounded_full()
                                        .bg(rgb(self.colors.blue)),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(single_line(&row.sender)),
                            )
                            .when(row.flag != outlook_core::FlagStatus::NotFlagged, |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(rgb(self.colors.blue))
                                        .child(match row.flag {
                                            outlook_core::FlagStatus::Flagged => "Flagged",
                                            outlook_core::FlagStatus::Complete => "Done",
                                            outlook_core::FlagStatus::NotFlagged => "",
                                        }),
                                )
                            })
                            .when(row.has_attachments, |d| {
                                d.child(icon(clip, self.colors.muted).size_4().flex_shrink_0())
                            })
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(rgb(if unread {
                                        self.colors.blue
                                    } else {
                                        self.colors.muted
                                    }))
                                    .child(time_label(row, self.config.is_some())),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .truncate()
                            .when(unread, |d| {
                                d.font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(self.colors.blue))
                            })
                            .child(single_line(&row.subject)),
                    )
                    .child(
                        line()
                            .flex_shrink_0()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .text_color(rgb(self.colors.muted))
                                    .child(single_line(&row.preview)),
                            )
                            .when(!row.categories.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(rgb(self.colors.muted))
                                        .child(single_line(&row.categories.join(", "))),
                                )
                            }),
                    ),
            )
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if event.modifiers().control && this.config.is_none() && this.search.is_none() {
                    this.toggle_row(index, cx);
                } else {
                    this.search = None;
                    this.select_row(index, cx)
                }
            }))
    }

    fn list_pane(&self) -> Div {
        div()
            .flex()
            .flex_col()
            .w(px(if self.compact {
                275.
            } else {
                self.panes.list()
            }))
            .flex_shrink_0()
            .border_r_1()
            .border_color(rgb(self.colors.border))
    }

    fn conversations(&self, cx: &mut Context<Self>) -> Div {
        if let Some(search) = &self.search {
            return self.search_results(search, cx);
        }
        let folder = self.folder();
        let count = folder.rows().len();
        let list = uniform_list(
            "conversations",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                if this.auto_page
                    && this.model.pending.is_none()
                    && range.end > 1
                    && range.end.saturating_add(3) >= this.folder().rows().len()
                    && this.mail().next_page().is_some()
                {
                    this.more(cx);
                }
                range
                    .map(|index| this.conversation_row(index, this.selected == Some(index), cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.list_scroll)
        .flex_1();
        self.list_pane()
            .child(
                self.header()
                    .px_5()
                    .child(div().truncate().child(folder_name(folder)))
                    .when_some(folder.unread, |d, n| {
                        d.child(self.detail(format!("{n} unread")))
                    }),
            )
            .when(count > 0, |d| d.child(list))
            .when(count == 0, |d| {
                d.child(self.empty(if self.model.pending == Some(Action::More) {
                    "Loading conversations…"
                } else if self.mail().next_page().is_some() {
                    "Folder unavailable · F5 to retry"
                } else {
                    "This folder is empty"
                }))
            })
            .when(
                count > 0
                    && (!self.auto_page || self.model.pending == Some(Action::More))
                    && self.mail().next_page().is_some(),
                |d| {
                    d.child(
                        line()
                            .id("more")
                            .h_10()
                            .justify_center()
                            .text_color(rgb(self.colors.blue))
                            .cursor_pointer()
                            .child(if self.model.pending == Some(Action::More) {
                                "Loading…"
                            } else {
                                "Load more"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.auto_page = true;
                                this.more(cx);
                            })),
                    )
                },
            )
    }
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.panes.layout(window.viewport_size().width.into());
        self.compact = window.viewport_size().width < px(940.);
        if !self.compact {
            self.drawer = false;
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(self.colors.surface))
            .text_color(rgb(self.colors.ink))
            .font_family("Cantarell")
            .text_size(px(15.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_move(cx.listener(Self::drag_pane))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.panes.dragging = None),
            )
            .child(self.titlebar(window, cx))
            .when(self.account_menu, |d| {
                if self.confirm_sign_out {
                    return d.child(
                        line()
                            .min_h_12()
                            .px_5()
                            .gap_4()
                            .bg(rgb(self.colors.sidebar))
                            .child(div().flex_1().child(
                                "Remove this device’s Outlook sign-in and discard any local draft?",
                            ))
                            .child(
                                div()
                                    .id("cancel-sign-out")
                                    .cursor_pointer()
                                    .child("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_sign_out = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("confirm-sign-out")
                                    .cursor_pointer()
                                    .text_color(rgb(self.colors.blue))
                                    .child("Sign out")
                                    .on_click(cx.listener(|this, _, _, cx| this.sign_out(cx))),
                            ),
                    );
                }
                d.child(
                    line()
                        .h_12()
                        .px_5()
                        .gap_4()
                        .bg(rgb(self.colors.sidebar))
                        .child(div().truncate().flex_1().child(self.model.address.clone()))
                        .when(
                            self.model.mail.is_some() && !self.model.mode.startup_page,
                            |d| {
                                d.child(
                                    div()
                                        .id("auto-read")
                                        .cursor_pointer()
                                        .text_sm()
                                        .text_color(rgb(self.colors.blue))
                                        .child(if self.auto_read {
                                            "Auto-read first message this session · On"
                                        } else {
                                            "Auto-read first message this session · Off"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.auto_read = !this.auto_read;
                                            cx.notify();
                                        })),
                                )
                            },
                        )
                        .child(
                            line()
                                .id("sign-out")
                                .cursor_pointer()
                                .text_color(rgb(self.colors.blue))
                                .child("Sign out locally…")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.confirm_sign_out = true;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(self.composing(), |d| d.child(self.composition(cx)))
            .when(
                self.model.mail.is_some() && !self.composing() && self.calendar.open,
                |d| d.child(self.calendar_view(cx)),
            )
            .when(
                self.model.mail.is_some() && !self.composing() && !self.calendar.open,
                |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .when(!self.compact || self.drawer, |d| d.child(self.sidebar(cx)))
                            .when(!self.compact, |d| {
                                d.child(self.divider(Divider::Folders, cx))
                            })
                            .when(!self.compact || !self.drawer, |d| {
                                d.child(self.conversations(cx))
                            })
                            .when(!self.compact, |d| d.child(self.divider(Divider::List, cx)))
                            .child(self.reading_pane(cx)),
                    )
                },
            )
            .when(self.model.mail.is_none(), |d| {
                let state = self.model.state.unwrap_or(State::SignedOut);
                let unauthorized = state == State::Failed(outlook_web::Error::StartupUnauthorized);
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .flex_1()
                        .px_6()
                        .gap_5()
                        .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(
                            if self.activation_failed {
                                "Rusty Outlook couldn’t open"
                            } else if unauthorized {
                                "Mailbox access unavailable"
                            } else if self.config.is_some() {
                                "Synthetic mailbox"
                            } else {
                                "Microsoft account"
                            },
                        ))
                        .child(if self.signing_out {
                            "Signing out…"
                        } else if !self.model.status.is_empty() {
                            self.model.status
                        } else if self.config.is_some() && !unauthorized {
                            match state {
                                State::Failed(outlook_web::Error::Expired) => {
                                    "Simulated session expiry. Retry to reopen the demo."
                                }
                                State::Failed(outlook_web::Error::AccessDenied) => {
                                    "Simulated access denial. No mail is available until retry."
                                }
                                State::AwaitingInteraction => "Loading synthetic mail…",
                                _ => "Synthetic mailbox unavailable.",
                            }
                        } else {
                            live::description(state)
                        })
                        .when(
                            self.config.is_none() && state == State::AwaitingInteraction,
                            |d| {
                                d.child(
                                    div()
                                        .id("cancel-connect")
                                        .cursor_pointer()
                                        .text_color(rgb(self.colors.blue))
                                        .child("Cancel")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.cancel_connect(cx)),
                                        ),
                                )
                            },
                        )
                        .when(unauthorized, |d| {
                            d.child(div().text_sm().text_color(rgb(self.colors.muted)).child(
                                if self.config.is_some() {
                                    "Simulated startup failure. No browser was opened."
                                } else {
                                    "The sign-in window closed before Outlook verified the mailbox."
                                },
                            ))
                        })
                        .when(
                            !self.activation_failed
                                && !self.signing_out
                                && state != State::AwaitingInteraction,
                            |d| {
                                d.child(
                                    line()
                                        .id("connect")
                                        .cursor_pointer()
                                        .bg(rgb(self.colors.blue))
                                        .text_color(rgb(self.colors.surface))
                                        .rounded_md()
                                        .px_4()
                                        .py_2()
                                        .child(if self.config.is_some() {
                                            "Retry demo"
                                        } else if !self.needs_sign_in() {
                                            "Retry connection"
                                        } else {
                                            "Sign in"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                                )
                            },
                        ),
                )
            })
            .child(
                line()
                    .h_9()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(rgb(self.colors.border))
                    .px_5()
                    .gap_5()
                    .text_sm()
                    .text_color(rgb(self.colors.muted))
                    .bg(rgb(self.colors.sidebar))
                    .child(div().flex_1().truncate().child(self.status()))
                    .when(self.model.mail.is_some() && !self.writing(), |d| {
                        d.child(
                            line()
                                .id("refresh")
                                .cursor_pointer()
                                .text_color(rgb(self.colors.blue))
                                .child(if self.model.pending.is_some() {
                                    "Cancel · Esc"
                                } else {
                                    "Refresh · F5"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.model.pending.is_some() {
                                        this.cancel(cx)
                                    } else {
                                        this.refresh(cx)
                                    }
                                })),
                        )
                    })
                    .when(self.config.is_some(), |d| {
                        d.child(
                            line()
                                .id("switch")
                                .cursor_pointer()
                                .text_color(rgb(self.colors.blue))
                                .child("Switch demo · F6")
                                .on_click(cx.listener(|this, _, _, cx| this.switch_demo(cx))),
                        )
                    })
                    .when(
                        self.config.is_none()
                            && !self.composing()
                            && self.model.state.is_some_and(|s| {
                                !matches!(s, State::SignedOut | State::AwaitingInteraction)
                            }),
                        |d| {
                            d.child(
                                line()
                                    .id("account")
                                    .cursor_pointer()
                                    .text_color(rgb(self.colors.blue))
                                    .child("Account")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirm_sign_out = false;
                                        this.account_menu = !this.account_menu;
                                        cx.notify();
                                    })),
                            )
                        },
                    ),
            )
    }
}

impl Reader {
    fn titlebar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let hover = self.colors.border;
        let client = matches!(window.window_decorations(), Decorations::Client { .. });
        line()
            .h(px(54.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(self.colors.border))
            .px_5()
            .gap_5()
            .child(
                line()
                    .flex_1()
                    .h_full()
                    .gap_3()
                    .when(client, |d| {
                        d.on_mouse_down(MouseButton::Left, |event, window, _| {
                            if event.click_count == 2 {
                                window.zoom_window();
                            } else {
                                window.start_window_move();
                            }
                        })
                    })
                    .child(
                        line()
                            .size_8()
                            .rounded_lg()
                            .justify_center()
                            .bg(rgb(0xc94e29))
                            .child(icon("M3 5h18v14H3z M3 6l9 7 9-7", 0xffffff).size_5()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Rusty Outlook"),
                    )
                    .child(
                        line()
                            .gap_2()
                            .text_sm()
                            .text_color(rgb(self.colors.muted))
                            .child(icon(
                                "M12 3 4 6v6q0 5 8 9 8-4 8-9V6z M8 12l3 3 5-6",
                                self.colors.accent,
                            ))
                            .when(!self.compact, |d| d.child("Remote content blocked")),
                    ),
            )
            .when(self.model.mail.is_some() && !self.composing(), |d| {
                d.when(!self.writing(), |d| {
                    d.child(self.read_button(
                        "toggle-calendar",
                        if self.calendar.open {
                            "Mail"
                        } else {
                            "Calendar"
                        },
                        Self::toggle_calendar,
                        cx,
                    ))
                    .when(!self.calendar.open, |d| {
                        d.child(self.read_button(
                            "new-mail",
                            if self.composer.is_some() {
                                "Resume draft"
                            } else {
                                "New mail"
                            },
                            Self::start_mail,
                            cx,
                        ))
                    })
                })
                .when(!self.calendar.open, |d| d.child(self.search_field(cx)))
            })
            .when(
                self.compact && self.model.mail.is_some() && !self.composing(),
                |d| {
                    d.child(
                        line()
                            .id("drawer")
                            .cursor_pointer()
                            .rounded_md()
                            .bg(rgb(self.colors.wash))
                            .text_color(rgb(self.colors.blue))
                            .text_sm()
                            .px_3()
                            .py_1()
                            .child(if self.drawer {
                                "List · F9"
                            } else {
                                "Folders · F9"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.drawer = !this.drawer;
                                cx.notify();
                            })),
                    )
                },
            )
            .child(
                line()
                    .id("theme")
                    .cursor_pointer()
                    .rounded_md()
                    .bg(rgb(self.colors.sidebar))
                    .text_sm()
                    .px_3()
                    .py_1()
                    .child(if self.colors.surface == LIGHT.surface {
                        "Dark · D"
                    } else {
                        "Light · D"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.theme(cx))),
            )
            .when(client, |d| {
                d.child(
                    line()
                        .id("minimize")
                        .size_7()
                        .rounded_full()
                        .bg(rgb(self.colors.sidebar))
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(hover)))
                        .child(icon("M6 17h12", self.colors.ink))
                        .on_click(|_, window, _| window.minimize_window()),
                )
                .child(
                    line()
                        .id("close")
                        .size_7()
                        .rounded_full()
                        .bg(rgb(self.colors.sidebar))
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(hover)))
                        .child(icon("M6 6l12 12 M6 18 18 6", self.colors.ink))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.allow_close(cx) {
                                window.remove_window();
                            }
                        })),
                )
            })
    }
}

fn rtl(text: &str) -> bool {
    unicode_bidi::get_base_direction(text) == unicode_bidi::Direction::Rtl
}

// GPUI's truncate() still lays out explicit line breaks. Keep each field on
// one line in the fixed-height list, leaving the original excerpt intact.
fn single_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    line
}

fn folder_name(folder: &Folder) -> String {
    folder
        .name
        .as_deref()
        .unwrap_or("Unnamed folder")
        .to_owned()
}

fn time_label(row: &Conversation, demo: bool) -> String {
    if demo {
        return clock(row.received_at);
    }
    let Ok(time) = jiff::Timestamp::try_from(row.received_at) else {
        return "—".into();
    };
    let time = time.to_zoned(jiff::tz::TimeZone::system());
    let today = jiff::Zoned::now().date();
    let format = if time.date() == today {
        "%H:%M"
    } else {
        "%Y-%m-%d"
    };
    time.strftime(format).to_string()
}

fn local_time(time: SystemTime, format: &str) -> String {
    jiff::Timestamp::try_from(time)
        .map(|t| {
            t.to_zoned(jiff::tz::TimeZone::system())
                .strftime(format)
                .to_string()
        })
        .unwrap_or_default()
}

fn clock(time: SystemTime) -> String {
    let seconds = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|t| t.as_secs() % 86400)
        .unwrap_or_else(|e| (86400 - e.duration().as_secs() % 86400) % 86400);
    format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60)
}

fn line() -> Div {
    div().flex().items_center()
}

impl Reader {
    fn header(&self) -> Div {
        line()
            .h_16()
            .flex_shrink_0()
            .gap_3()
            .justify_between()
            .border_b_1()
            .border_color(rgb(self.colors.border))
            .text_xl()
            .font_weight(FontWeight::SEMIBOLD)
    }

    fn detail(&self, text: String) -> Div {
        div()
            .flex_shrink_0()
            .text_sm()
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(self.colors.muted))
            .child(text)
    }

    fn empty(&self, label: &'static str) -> Div {
        line()
            .flex_1()
            .justify_center()
            .text_color(rgb(self.colors.muted))
            .child(label)
    }
}
fn icon(path: &'static str, color: u32) -> Svg {
    let data = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{path}" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
    );
    svg()
        .data(data.as_bytes())
        .size(px(18.))
        .text_color(rgb(color))
}

fn avatar(sender: &str) -> Div {
    let initials = sender
        .split_whitespace()
        .filter_map(|s| s.chars().next())
        .take(2)
        .collect::<String>();
    let (bg, fg) = if sender == "You" {
        (0xd9f3ec, 0x16604f)
    } else {
        (0xe5e7ff, 0x45458b)
    };
    line()
        .size_10()
        .rounded_full()
        .justify_center()
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(initials)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_fields_fit_one_line_without_losing_words_or_direction_marks() {
        assert_eq!(
            single_line("  Hello,\r\n\r\n\tمرحبا\u{200f}\u{2028}Studio\u{2029}2\n"),
            "Hello, مرحبا\u{200f} Studio 2"
        );
        assert_eq!(single_line(" \t\n\r\n"), "");
        assert_eq!(single_line("One line"), "One line");
    }
}
