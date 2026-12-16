//! One serial worker per connection. GPUI never waits on a network operation.
//! Dropping the worker cancels the pipe, joins Chromium and drops queued mail.
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use outlook_core::{ConversationId, Mailbox, PageRequest};
use outlook_web::{Error, Inbox, Messages, Page, Session, State};

pub enum Request {
    Page(PageRequest),
    Thread(ConversationId),
}

pub enum Update {
    Connected(Inbox),
    Page(PageRequest, Page),
    Thread(ConversationId, Messages),
    Failed(Error),
}

pub struct Worker {
    commands: mpsc::Sender<Request>,
    cancel: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
}

impl Worker {
    pub fn start() -> (Self, async_channel::Receiver<Update>) {
        let (commands, incoming) = mpsc::channel();
        let (updates, receiver) = async_channel::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let join = thread::spawn(move || {
            if let Err(error) = run(stop, incoming, &updates) {
                let _ = updates.send_blocking(Update::Failed(error));
            }
        });
        (
            Self {
                commands,
                cancel,
                join: Some(join),
            },
            receiver,
        )
    }

    pub fn request(&self, command: Request) {
        let _ = self.commands.send(command);
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run(
    stop: Arc<AtomicBool>,
    commands: mpsc::Receiver<Request>,
    updates: &async_channel::Sender<Update>,
) -> Result<(), Error> {
    let (mut session, inbox) = Session::connect(stop.clone())?;
    if updates.send_blocking(Update::Connected(inbox)).is_err() {
        return Ok(());
    }
    let mut checked = Instant::now();
    let mut verified = checked;
    while !stop.load(Ordering::Relaxed) {
        let request = match commands.recv_timeout(Duration::from_millis(150)) {
            Ok(request) => request,
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                if checked.elapsed() >= Duration::from_secs(3) {
                    session.check()?;
                    checked = Instant::now();
                }
                if verified.elapsed() >= Duration::from_secs(120) {
                    session.verify()?;
                    verified = Instant::now();
                }
                continue;
            }
        };
        let update = match request {
            Request::Page(request) => {
                let page = session.page(request.folder(), request.position())?;
                Update::Page(request, page)
            }
            Request::Thread(id) => {
                let messages = session.thread(&id, None, &[])?;
                Update::Thread(id, messages)
            }
        };
        verified = Instant::now();
        if updates.send_blocking(update).is_err() {
            break;
        }
    }
    Ok(())
}

pub fn description(state: State) -> &'static str {
    match state {
        State::SignedOut => "Signed out of Rusty Outlook on this device.",
        State::AwaitingInteraction => {
            "Checking your mailbox. Complete any Microsoft prompts in the separate Chromium window."
        }
        State::Connected => "Connected · Read only",
        State::Failed(error) => match error {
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
            Error::Checkpoint | Error::Protocol | Error::Http(_) => {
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

/// The event generation invalidates even an already queued reply from an
/// earlier worker. PageRequest independently protects folder switches.
#[derive(Default)]
pub struct Model {
    pub mail: Option<Mailbox>,
    pub state: Option<State>,
    pub address: String,
    pub generation: u64,
    pub page: Option<PageRequest>,
    pending: HashSet<ConversationId>,
    pub notes: HashMap<ConversationId, String>,
}

impl Model {
    pub fn new(mail: Option<Mailbox>) -> Self {
        Self {
            mail,
            ..Default::default()
        }
    }

    pub fn reset(&mut self, state: State) {
        *self = Self {
            state: Some(state),
            generation: self.generation + 1,
            ..Self::default()
        };
    }

    pub fn apply(&mut self, generation: u64, update: Update) {
        if self.generation != generation {
            return;
        }
        match update {
            Update::Connected(inbox) => {
                self.address = inbox.address;
                self.mail = Some(inbox.mail);
                self.state = Some(State::Connected);
            }
            Update::Failed(error) => self.reset(State::Failed(error)),
            Update::Page(request, page) => {
                if self.page.as_ref() == Some(&request) {
                    self.page = None;
                }
                if let Some(mail) = &mut self.mail {
                    mail.merge_page(&request, page.rows, page.next);
                }
            }
            Update::Thread(id, messages) => {
                self.pending.remove(&id);
                if let Some(mail) = &mut self.mail {
                    let mut note = Vec::new();
                    if messages.unsupported > 0 {
                        note.push(format!("{} unsupported", messages.unsupported));
                    }
                    if messages.truncated {
                        note.push("Partial thread".into());
                    }
                    if !note.is_empty() {
                        self.notes.insert(id.clone(), note.join(" · "));
                    }
                    mail.thread_mut(id).merge(
                        messages
                            .items
                            .into_iter()
                            .map(Ok)
                            .chain(messages.failed.into_iter().map(Err)),
                    );
                }
            }
        }
    }

    pub fn thread_request(&mut self, index: usize) -> Option<Request> {
        let mail = self.mail.as_ref()?;
        let id = mail.active_folder()?.rows().get(index)?.id.clone();
        if self.state != Some(State::Connected)
            || mail.thread(&id).is_some()
            || !self.pending.insert(id.clone())
        {
            return None;
        }
        Some(Request::Thread(id))
    }

    pub fn page_request(&mut self) -> Option<Request> {
        let request = self.mail.as_ref()?.next_page()?;
        if self.state != Some(State::Connected) || self.page.as_ref() == Some(&request) {
            return None;
        }
        self.page = Some(request.clone());
        Some(Request::Page(request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    fn connected() -> Update {
        Update::Connected(Inbox {
            address: "reader@example.invalid".into(),
            mail: demo::mailbox(),
        })
    }

    #[test]
    fn queued_mail_cannot_reopen_a_signed_out_or_failed_session() {
        let mut model = Model::default();
        model.reset(State::AwaitingInteraction);
        model.apply(1, connected());
        assert_eq!(model.state, Some(State::Connected));
        model.reset(State::SignedOut);
        model.apply(1, connected());
        assert!(model.mail.is_none());
        assert!(model.address.is_empty());
        model.reset(State::AwaitingInteraction);
        model.apply(3, connected());
        model.apply(3, Update::Failed(Error::Expired));
        model.apply(3, connected());
        assert!(model.mail.is_none());
        assert_eq!(model.state, Some(State::Failed(Error::Expired)));
    }

    #[test]
    fn an_unread_row_requests_one_thread_and_keeps_counts_on_completion() {
        use outlook_core::{Change, Conversation, FolderUpdate, UnreadCounts};
        let mut model = Model::default();
        model.apply(0, connected());
        let mail = model.mail.as_mut().unwrap();
        let id = "other".parse().unwrap();
        mail.merge_folder(FolderUpdate {
            id,
            name: None,
            parent: Change::Omitted,
            unread: Some(1),
        });
        mail.select_folder(&"other".parse().unwrap());
        let request = mail.next_page().unwrap();
        mail.merge_page(
            &request,
            [Conversation {
                id: "opaque".parse().unwrap(),
                subject: "Test".into(),
                sender: "Test".into(),
                received_at: std::time::UNIX_EPOCH,
                preview: String::new(),
                unread: UnreadCounts {
                    in_folder: 1,
                    global: 3,
                },
                has_attachments: false,
            }],
            None,
        );
        let Some(Request::Thread(id)) = model.thread_request(0) else {
            panic!()
        };
        assert!(model.thread_request(0).is_none());
        model.apply(
            0,
            Update::Thread(
                id.clone(),
                Messages {
                    items: vec![],
                    unsupported: 1,
                    truncated: true,
                    ..Default::default()
                },
            ),
        );
        assert!(model.notes[&id].contains("unsupported"));
        assert!(model.thread_request(0).is_none());
        let folder = model.mail.as_ref().unwrap().active_folder().unwrap();
        assert_eq!(folder.unread, Some(1));
        assert!(folder.rows()[0].unread.is_unread_in_folder());
    }

    #[test]
    fn late_page_after_switch_does_not_clear_newer_request() {
        let mut model = Model::default();
        model.apply(0, connected());
        for name in ["first", "second"] {
            let mail = model.mail.as_mut().unwrap();
            let id = name.parse().unwrap();
            mail.merge_folder(outlook_core::FolderUpdate {
                id,
                name: None,
                parent: outlook_core::Change::Omitted,
                unread: None,
            });
        }
        model
            .mail
            .as_mut()
            .unwrap()
            .select_folder(&"first".parse().unwrap());
        let Some(Request::Page(first)) = model.page_request() else {
            panic!()
        };
        assert!(model.page_request().is_none());
        model
            .mail
            .as_mut()
            .unwrap()
            .select_folder(&"second".parse().unwrap());
        let Some(Request::Page(second)) = model.page_request() else {
            panic!()
        };
        model.apply(
            0,
            Update::Page(
                first,
                Page {
                    rows: vec![],
                    next: None,
                },
            ),
        );
        assert_eq!(model.page, Some(second));
    }
}
