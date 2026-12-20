use super::*;
use outlook_web::{DraftCommand as Command, DraftResult as Result, FolderRole, SavedDraft};

#[derive(Default)]
pub(super) struct State {
    saved: Option<SavedDraft>,
    revision: u64,
    clean: u64,
    saving: Option<u64>,
    status: Option<&'static str>,
    blocked: bool,
    check_sent: bool,
    timer: Option<gpui::Task<()>>,
}

impl Composer {
    fn content(&self) -> Draft {
        let [to, cc, bcc, subject, body] = self.fields.each_ref().map(|f| f.text.clone());
        Draft {
            reference: self.reference.clone(),
            to,
            cc,
            bcc,
            subject,
            body,
        }
    }

    fn clean(&self) -> bool {
        self.state.saved.is_some()
            && self.state.clean == self.state.revision
            && self.files.is_empty()
    }

    pub(super) fn may_close(&self) -> bool {
        self.clean() && !self.state.blocked
    }
}

impl Reader {
    fn cloud_drafts(&self) -> bool {
        self.config.is_none()
            && !self.model.mode.startup_page
            && self.model.mode.access.lists == Access::Verified
            && self
                .model
                .mode
                .roles
                .values()
                .any(|r| *r == FolderRole::Drafts)
    }

    pub(in crate::desktop) fn can_open_draft(&self, item: &Item) -> bool {
        self.cloud_drafts()
            && item.details.is_draft == Some(true)
            && item
                .folder
                .as_ref()
                .and_then(|id| self.model.mode.roles.get(id))
                == Some(&FolderRole::Drafts)
            && self.composer.is_none()
            && !self.writing()
    }

    pub(in crate::desktop) fn edit_draft_button(
        &self,
        item: &Item,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = item.id.clone();
        div()
            .id(("edit-draft", index))
            .cursor_pointer()
            .text_color(rgb(self.colors.blue))
            .child("Edit draft")
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(conv) = this.selected_id()
                    && this.composer.is_none()
                {
                    this.request(Action::Draft(Arc::new(Command::Open(conv, id.clone()))), cx);
                }
            }))
    }

    pub(super) fn changed(&mut self, cx: &mut Context<Self>) {
        let cloud = self.cloud_drafts();
        let Some(d) = self.composer.as_mut() else {
            return;
        };
        d.state.revision += 1;
        if !cloud || d.state.blocked {
            return;
        }
        d.state.status = None;
        let token = d.token.clone();
        let revision = d.state.revision;
        d.state.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.composer.as_ref().is_some_and(|d| {
                    Rc::ptr_eq(&token, &d.token)
                        && revision == d.state.revision
                        && !d.discard
                        && !d.state.blocked
                }) {
                    this.save_draft(cx);
                }
            });
        }));
    }

    pub(super) fn save_draft(&mut self, cx: &mut Context<Self>) {
        if !self.cloud_drafts() || self.writing() {
            return;
        }
        let Some(d) = self.composer.as_mut() else {
            return;
        };
        if d.state.blocked || d.discard || d.clean() {
            return;
        }
        let draft = d.content();
        if let Err(error) = draft.validate(false) {
            d.state.status = Some(error.message());
            cx.notify();
            return;
        }
        if draft == Draft::default() && d.state.saved.is_none() && d.files.is_empty() {
            return;
        }
        d.state.saving = Some(d.state.revision);
        d.state.timer = None;
        let version = d.state.saved.as_ref().map(|s| s.version.clone());
        self.request(Action::Draft(Arc::new(Command::Save(draft, version))), cx);
    }

    fn send_draft(&mut self, cx: &mut Context<Self>) {
        if !self.cloud_drafts() || self.writing() {
            return;
        }
        let Some(d) = self.composer.as_mut() else {
            return;
        };
        if !d.clean() || d.state.blocked || d.discard {
            return;
        }
        if let Err(e) = d.content().validate(true) {
            d.state.status = Some(e.message());
            cx.notify();
            return;
        }
        let saved = d.state.saved.clone().unwrap();
        self.request(Action::Draft(Arc::new(Command::Send(saved))), cx);
    }

    pub(super) fn discard_draft(&mut self, cx: &mut Context<Self>) {
        if self.writing() {
            return;
        }
        if let Some(d) = self.composer.as_mut()
            && d.discard
            && !d.state.blocked
            && let Some(saved) = &d.state.saved
        {
            d.discard = false;
            let command = Command::Discard(saved.version.clone());
            self.request(Action::Draft(Arc::new(command)), cx);
        } else {
            self.composer = None;
            cx.notify();
        }
    }

    pub(in crate::desktop) fn finish_draft(&mut self, result: Result, cx: &mut Context<Self>) {
        let Some(Action::Draft(command)) = self.model.pending.take() else {
            return;
        };
        let Some(mail) = self.model.mail.as_mut() else {
            return;
        };
        live::invalidate_draft(mail, &self.model.mode, &command, &result);
        let mut refresh = matches!(
            self.model.mode.roles.get(&self.folder().id),
            Some(FolderRole::Drafts | FolderRole::Sent)
        );
        match result {
            Result::Opened(saved) => {
                let mut d = Composer::new(saved.draft.clone(), self.mail());
                d.state.saved = Some(saved);
                self.composer = Some(Box::new(d));
                refresh = false;
            }
            Result::Sent | Result::Discarded => {
                self.composer = None;
                self.model.status = if matches!(result, Result::Sent) {
                    "Sent · Confirmed in Sent Items"
                } else {
                    "Draft discarded"
                };
            }
            Result::Saved(saved) => {
                if let Some(d) = self.composer.as_mut() {
                    d.state.saved = Some(saved);
                    d.state.clean = d.state.saving.take().unwrap_or(d.state.revision);
                    d.state.status = None;
                    if d.state.clean != d.state.revision {
                        self.changed(cx);
                    }
                }
            }
            _ => {
                let sent = matches!(&*command, Command::Send(_) | Command::CheckSent(_));
                let msg = match result {
                    Result::Submitted => {
                        "Submitted · Waiting for a Sent Items copy. Do not resend."
                    }
                    Result::Uncertain if sent => {
                        "Delivery uncertain · Check Sent Items before sending again."
                    }
                    Result::Uncertain => "Change uncertain · Check Drafts before trying again.",
                    Result::Conflict => "Draft changed or unsupported. Check Drafts and reopen it.",
                    Result::Rejected => "Outlook declined this message. Review the draft.",
                    _ => "Couldn’t check the draft. Try again later.",
                };
                self.model.status = msg;
                if let Some(d) = self.composer.as_mut() {
                    d.state.status = Some(msg);
                    d.state.saving = None;
                    d.state.timer = None;
                    d.state.blocked |= matches!(
                        result,
                        Result::Uncertain | Result::Submitted | Result::Conflict
                    );
                    d.state.check_sent |=
                        sent && d.state.blocked && !matches!(result, Result::Conflict);
                    d.open = true;
                }
                refresh = false;
            }
        }
        if refresh {
            self.refresh(cx);
        }
        cx.notify();
    }

    pub(super) fn frozen(&self) -> bool {
        self.composer.as_ref().is_some_and(|d| d.state.blocked)
            || matches!(&self.model.pending,Some(Action::Draft(command)) if !matches!(&**command,Command::Save(..)))
    }

    pub(super) fn draft_bar(&self, cx: &mut Context<Self>) -> Div {
        let d = self.composer.as_ref().unwrap();
        let active = self.cloud_drafts();
        let pending = self.writing();
        let status = if !active {
            "Local draft · Cleared when this session ends"
        } else if let Some(Action::Draft(c)) = &self.model.pending {
            match &**c {
                Command::Send(_) => "Sending…",
                Command::Discard(_) => "Discarding…",
                Command::CheckSent(_) => "Checking Sent Items…",
                _ => "Saving draft…",
            }
        } else if let Some(status) = d.state.status {
            status
        } else if !d.files.is_empty() {
            "Remove pending files before sending"
        } else if d.clean() {
            "Saved to Drafts"
        } else {
            "Unsaved changes"
        };
        let can_send = d.clean()
            && self
                .model
                .mode
                .roles
                .values()
                .any(|r| *r == FolderRole::Sent);
        line()
            .gap_3()
            .text_sm()
            .when(active && !pending && !d.state.blocked, |bar| {
                if can_send {
                    bar.child(self.read_button("send", "Send", Self::send_draft, cx))
                } else if !d.clean() {
                    bar.child(self.read_button("save", "Save draft", Self::save_draft, cx))
                } else {
                    bar
                }
            })
            .when(d.state.check_sent && !pending, |bar| {
                bar.child(self.read_button(
                    "check-sent",
                    "Check Sent Items",
                    |this, cx| {
                        if let Some(saved) =
                            this.composer.as_ref().and_then(|d| d.state.saved.as_ref())
                        {
                            this.request(
                                Action::Draft(Arc::new(Command::CheckSent(saved.version.clone()))),
                                cx,
                            );
                        }
                    },
                    cx,
                ))
            })
            .child(
                div()
                    .flex_1()
                    .text_color(rgb(if d.state.blocked {
                        self.colors.ink
                    } else {
                        self.colors.muted
                    }))
                    .child(status),
            )
    }

    pub(super) fn hide_draft(&mut self, cx: &mut Context<Self>) {
        if self.writing() {
            return;
        }
        if let Some(d) = self.composer.as_mut() {
            if d.may_close() {
                self.composer = None;
            } else {
                d.open = false;
            }
        }
        cx.notify();
    }

    pub(super) fn discard_prompt(&self) -> &'static str {
        let d = self.composer.as_ref().unwrap();
        if d.state.blocked {
            "Close the local copy? Check Drafts and Sent Items for the server result."
        } else if d.state.saved.is_some() {
            "Move this draft to Deleted Items and discard unsaved edits?"
        } else {
            "Discard this unsaved draft?"
        }
    }

    pub(super) fn discard_label(&self) -> &'static str {
        if self.composer.as_ref().unwrap().state.blocked {
            "Close local copy"
        } else {
            "Discard draft"
        }
    }
}
