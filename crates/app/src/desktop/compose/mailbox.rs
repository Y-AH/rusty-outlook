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
    inherited: Vec<outlook_core::AttachmentId>,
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

    fn ready_to_send(&self, policy: Option<&outlook_web::LabelPolicy>) -> bool {
        policy.is_some_and(|p| p.resolve(self.label_id.as_deref()).is_ok())
            && self.clean()
            && !self.state.blocked
            && !self.discard
            && self.state.inherited.is_empty()
            && !self.picking
    }

    fn clean(&self) -> bool {
        self.state.saved.is_some()
            && self.state.clean == self.state.revision
            && self.files.is_empty()
    }

    pub(super) fn may_close(&self) -> bool {
        self.clean() && !self.state.blocked && !self.picking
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
        let policy = self.model.mode.label_policy.clone();
        let Some(d) = self.composer.as_mut() else {
            return;
        };
        if !d.ready_to_send(policy.as_deref()) {
            return;
        }
        if let Err(e) = d.content().validate(true) {
            d.state.status = Some(e.message());
            cx.notify();
            return;
        }
        let saved = d.state.saved.clone().unwrap();
        let label_id = d.label_id.clone();
        self.request(Action::Draft(Arc::new(Command::Send(saved, label_id))), cx);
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
        let inherited = matches!(result, Result::ReviewAttachments(_));
        match result {
            Result::Opened(saved) => {
                let default_label = self
                    .model
                    .mode
                    .label_policy
                    .as_ref()
                    .and_then(|p| p.default_label_id.clone());
                let mut d = Composer::new(saved.draft.clone(), self.mail(), default_label);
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
            Result::Saved(saved) | Result::ReviewAttachments(saved) => {
                if let Some(d) = self.composer.as_mut() {
                    if inherited {
                        d.state.inherited = saved
                            .attachments
                            .iter()
                            .filter_map(|a| a.id.clone())
                            .collect();
                    }
                    d.state.saved = Some(saved);
                    d.state.clean = d.state.saving.take().unwrap_or(d.state.revision);
                    d.state.status = None;
                    if d.state.clean != d.state.revision {
                        self.changed(cx);
                    } else if !d.files.is_empty() {
                        self.upload_next(cx);
                        refresh = false;
                    }
                }
            }
            _ => {
                let sent = matches!(&*command, Command::Send(..) | Command::CheckSent(_));
                let msg = match result {
                    Result::Submitted => {
                        "Submitted · Waiting for a Sent Items copy. Do not resend."
                    }
                    Result::Uncertain if sent => {
                        "Delivery uncertain · Check Sent Items before sending again."
                    }
                    Result::Uncertain => "Change uncertain · Check Drafts before trying again.",
                    Result::Conflict => "Draft changed or unsupported. Check Drafts and reopen it.",
                    Result::LabelPolicyUnavailable => {
                        "Choose a sensitivity label and send from Outlook."
                    }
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
        matches!(self.model.pending, Some(Action::Transfer(_)))
            || self.composer.as_ref().is_some_and(|d| d.state.blocked)
            || matches!(&self.model.pending,Some(Action::Draft(command)) if !matches!(&**command,Command::Save(..)))
    }

    pub(super) fn label_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let policy = self.model.mode.label_policy.as_ref()?;
        if policy.labels.is_empty() || !self.cloud_drafts() {
            return None;
        }
        let d = self.composer.as_ref()?;
        let frozen = self.frozen();
        let chosen = d.label_id.as_deref();
        let colors = self.colors;
        let heading = if policy.mandatory {
            "Sensitivity (required):"
        } else {
            "Sensitivity:"
        };
        let mut row = line()
            .flex_wrap()
            .gap_2()
            .text_sm()
            .child(div().text_color(rgb(colors.muted)).child(heading));
        for (idx, label) in policy.labels.iter().enumerate() {
            let selected = chosen.is_some_and(|id| id.eq_ignore_ascii_case(&label.id));
            let text = if label.protected {
                format!("{} (Outlook only)", label.display_name)
            } else {
                label.display_name.clone()
            };
            let id_owned = label.id.clone();
            let chip = div()
                .id(("sensitivity-label", idx))
                .px_2()
                .py_0p5()
                .rounded_sm()
                .border_1()
                .border_color(rgb(if selected { colors.blue } else { colors.border }))
                .text_color(rgb(if label.protected {
                    colors.muted
                } else if selected {
                    colors.blue
                } else {
                    colors.ink
                }))
                .when(!label.protected && !frozen, |el| {
                    el.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(comp) = this.composer.as_mut() {
                                comp.label_id = Some(id_owned.clone());
                                comp.state.status = None;
                                cx.notify();
                            }
                        }))
                })
                .child(text);
            row = row.child(chip);
        }
        Some(row)
    }

    pub(super) fn draft_bar(&self, cx: &mut Context<Self>) -> Div {
        let d = self.composer.as_ref().unwrap();
        let active = self.cloud_drafts();
        let pending = self.writing();
        let policy = self.model.mode.label_policy.as_deref();
        let needs_label = policy.is_some_and(|p| p.resolve(d.label_id.as_deref()).is_err());
        let status = if !active {
            "Local draft · Cleared when this session ends"
        } else if let Some(Action::Transfer(t)) = &self.model.pending {
            match &**t {
                Transfer::Upload(..) => "Uploading attachment…",
                Transfer::Remove(..) => "Removing attachment…",
                Transfer::Download(..) => "Downloading attachment…",
            }
        } else if let Some(Action::Draft(c)) = &self.model.pending {
            match &**c {
                Command::Send(..) => "Sending…",
                Command::Discard(_) => "Discarding…",
                Command::CheckSent(_) => "Checking Sent Items…",
                _ => "Saving draft…",
            }
        } else if let Some(status) = d.state.status {
            status
        } else if !d.state.inherited.is_empty() {
            "Outlook added files from the original message. Review and remove them before sending."
        } else if !d.files.is_empty() {
            "Waiting to upload"
        } else if d.clean() && policy.is_none() {
            "Saved to Drafts · Choose a sensitivity label and send in Outlook"
        } else if d.clean() && needs_label {
            "Saved to Drafts · Choose a sensitivity label to send"
        } else if d.clean() {
            "Saved to Drafts"
        } else {
            "Unsaved changes"
        };
        let can_send = d.ready_to_send(policy)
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
                if !d.files.is_empty() {
                    bar.child(self.read_button("upload","Upload files",Self::upload_next,cx))
                } else if can_send {
                    bar.child(self.read_button("send", "Send", Self::send_draft, cx))
                } else if !d.clean() {
                    bar.child(self.read_button("save", "Save draft", Self::save_draft, cx))
                } else {
                    bar
                }
            })
            .when(matches!(&self.model.pending,Some(Action::Transfer(t)) if matches!(&**t,Transfer::Upload(..))),|bar|
                bar.child(self.read_button("cancel-file","Cancel",Self::cancel_file,cx)))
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

use outlook_web::{Transfer, TransferResult};

impl Reader {
    pub(super) fn upload_next(&mut self, cx: &mut Context<Self>) {
        if !self.cloud_drafts() || self.writing() || self.frozen() {
            return;
        }
        let Some(d) = self.composer.as_mut() else {
            return;
        };
        let Some(path) = d.files.first() else { return };
        if d.state.saved.is_none() || d.state.revision != d.state.clean {
            self.save_draft(cx);
            return;
        }
        let task = Transfer::Upload(d.state.saved.as_ref().unwrap().clone(), path.clone());
        self.request(Action::Transfer(Arc::new(task)), cx);
    }

    pub(in crate::desktop) fn finish_transfer(
        &mut self,
        result: TransferResult,
        cx: &mut Context<Self>,
    ) {
        let Some(Action::Transfer(task)) = self.model.pending.take() else {
            return;
        };
        let Some(mail) = self.model.mail.as_mut() else {
            return;
        };
        live::invalidate_file(mail, &self.model.mode, &task);
        let downloading = matches!(&*task, Transfer::Download(..));
        let uncertain = matches!(result, TransferResult::Uncertain);
        let changed = matches!(result, TransferResult::Changed(_));
        let status = match result {
            TransferResult::Downloaded => "Attachment saved",
            TransferResult::Changed(saved) => {
                if let Some(d) = self.composer.as_mut() {
                    if let Transfer::Upload(_, path) = &*task {
                        d.files.retain(|p| p != path);
                    }
                    d.state
                        .inherited
                        .retain(|id| saved.attachments.iter().any(|a| a.id.as_ref() == Some(id)));
                    d.state.saved = Some(*saved);
                    d.state.status = None;
                    if self.worker.as_ref().is_some_and(Worker::file_cancelled) {
                        d.state.status =
                            Some("This upload finished before cancellation. Remove it to detach.");
                    } else {
                        self.upload_next(cx);
                    }
                }
                "Attachments updated"
            }
            TransferResult::Failed => "Couldn’t transfer this file. Check the file and try again.",
            TransferResult::Exists => "File exists. Choose a different name.",
            TransferResult::Size if downloading => "Downloads are limited to 25 MB.",
            TransferResult::Size => "Use files up to 10 MB each, at most 100 per draft.",
            TransferResult::Cancelled => "Cancelled",
            TransferResult::Uncertain => {
                "Attachment change uncertain. Reopen Drafts before sending."
            }
        };
        self.model.status = status;
        if !downloading
            && !changed
            && let Some(d) = self.composer.as_mut()
        {
            d.state.status = Some(status);
            d.state.blocked = uncertain;
        }
        cx.notify();
    }

    pub(super) fn saved_files(&self, cx: &mut Context<Self>) -> Div {
        let d = self.composer.as_ref().unwrap();
        let mut rows = div().id("uploaded").max_h(px(76.)).overflow_y_scroll();
        if let Some(saved) = &d.state.saved {
            for (i, file) in saved.attachments.iter().enumerate() {
                let Some(id) = file.id.clone() else {
                    continue;
                };
                let size = file
                    .size
                    .map(|s| format!(" · {} KB", s.div_ceil(1024)))
                    .unwrap_or_default();
                let name = outlook_web::safe_name(&file.name);
                rows = rows.child(
                    line()
                        .text_sm()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .child(format!("{name}{size} · Attached")),
                        )
                        .when(!self.writing() && !d.state.blocked && d.clean(), |r| {
                            r.child(
                                div()
                                    .id(("detach", i))
                                    .cursor_pointer()
                                    .text_color(rgb(self.colors.blue))
                                    .child("Remove")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(saved) = this
                                            .composer
                                            .as_ref()
                                            .and_then(|d| d.state.saved.as_ref())
                                        {
                                            this.request(
                                                Action::Transfer(Arc::new(Transfer::Remove(
                                                    saved.clone(),
                                                    id.clone(),
                                                ))),
                                                cx,
                                            );
                                        }
                                    })),
                            )
                        }),
                );
            }
        }
        div().child(rows)
    }
}
