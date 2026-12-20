//! Render only inert text. Expanding an item switches between local bodies.
use super::*;
use outlook_core::Thread;

impl Reader {
    pub(super) fn toggle_text(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id()
            && let Some(thread) = self.mail().thread(&id)
            && thread
                .items()
                .iter()
                .any(|item| item.alternate_text().is_some())
        {
            self.expanded = !self.expanded;
            cx.notify();
        }
    }

    fn received(&self, time: SystemTime) -> String {
        if self.config.is_some() {
            return format!("{} UTC", clock(time));
        }
        jiff::Timestamp::try_from(time)
            .map(|t| t.strftime("%Y-%m-%d · %H:%M UTC").to_string())
            .unwrap_or_default()
    }

    fn message(&self, thread: &Thread, item: &Item) -> Div {
        let sender = item.sender.as_deref().unwrap_or("Unknown sender");
        let folder = item.folder.as_ref().and_then(|id| self.mail().folder(id));
        let parent = thread
            .parent_item(&item.id)
            .and_then(|i| i.sender.as_deref());
        let (text, note) = match item.reading_text() {
            ReadingText::Unique(text) if self.expanded => {
                (item.alternate_text().unwrap_or(text), None)
            }
            ReadingText::Unique(text) | ReadingText::Normalized(text) => (text, None),
            ReadingText::Preview(text) => (text, Some("Preview only")),
            ReadingText::Unavailable => ("No plain text available.", None),
        };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_3()
            .pt_5()
            .pb_1()
            .border_b_1()
            .border_color(rgb(self.colors.border))
            .child(
                line()
                    .gap_3()
                    .child(avatar(sender))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(sender.to_owned()),
                            )
                            .when_some(parent, |d, name| {
                                let reply = if self.config.is_some() && name == "You" {
                                    "In reply to you".to_owned()
                                } else {
                                    format!("In reply to {name}")
                                };
                                d.child(self.detail(reply).truncate())
                            }),
                    )
                    .child(
                        div()
                            .max_w(gpui::relative(0.5))
                            .text_right()
                            .when_some(folder, |d, f| {
                                d.child(self.detail(folder_name(f)).truncate())
                            })
                            .when_some(item.received_at, |d, time| {
                                d.child(self.detail(self.received(time)).truncate())
                            }),
                    ),
            )
            .when_some(note, |d, label| d.child(self.detail(label.into())))
            .child(
                div()
                    .line_height(px(23.))
                    .children(text.splitn(256, "\n\n").map(|paragraph| {
                        div()
                            .w_full()
                            .mb_4()
                            .when(rtl(paragraph), |d| d.text_right())
                            .child(paragraph.to_owned())
                    })),
            )
    }

    fn reading_header(&self, row: &Conversation, label: String) -> Div {
        self.header()
            .h_auto()
            .min_h_16()
            .px_6()
            .py_2()
            .child(
                div()
                    .id("subject")
                    .flex_1()
                    .min_w_0()
                    .max_h(px(104.))
                    .overflow_y_scroll()
                    .line_height(px(26.))
                    .when(rtl(&row.subject), |d| d.text_right())
                    .child(single_line(&row.subject)),
            )
            .child(self.detail(label))
    }

    fn preview(&self, row: &Conversation, cx: &mut Context<Self>) -> Div {
        let pending = self.model.pending == Some(Action::Thread(row.id.clone()));
        let denied = self.model.mode.access.threads == Access::Unavailable;
        let when = self.received(row.received_at);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(self.reading_header(row, "Preview only".into()))
            .child(
                div()
                    .id("preview")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .px_6()
                    .py_5()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        line().flex_shrink_0().gap_3().child(avatar(&row.sender)).child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(row.sender.clone()),
                                )
                                .child(self.detail(when)),
                        ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .line_height(px(23.))
                            .when(rtl(&row.preview), |d| d.text_right())
                            .child(if row.preview.trim().is_empty() {
                                "No preview available.".to_owned()
                            } else {
                                row.preview.replace("\r\n", "\n").replace('\r', "\n")
                            }),
                    )
                    .when(row.has_attachments, |d| {
                        d.child(self.detail("Attachments unavailable".into()))
                    })
                    .child(
                        div()
                            .flex_shrink_0()
                            .border_t_1()
                            .border_color(rgb(self.colors.border))
                            .pt_4()
                            .child(
                                self.detail(
                                    if denied && self.config.is_some() {
                                        "Simulated refusal. Only the preview is available."
                                    } else if denied {
                                        "Outlook didn’t authorize full conversations. This preview may end mid-sentence."
                                    } else if pending {
                                        "Loading conversation…"
                                    } else if self.model.mode.startup_page {
                                        "This excerpt came with the initial Inbox page."
                                    } else {
                                        "The conversation has not loaded."
                                    }
                                    .into(),
                                ),
                            ),
                    )
                    .when(!pending && !denied, |d| {
                        d.child(
                            line().flex_shrink_0().child(
                                div()
                                    .id("open-thread")
                                    .cursor_pointer()
                                    .rounded_md()
                                    .px_3()
                                    .py_2()
                                    .bg(rgb(self.colors.blue))
                                    .text_color(rgb(self.colors.surface))
                                    .text_sm()
                                    .child("Open conversation · Enter")
                                    .hover(|s| s.opacity(0.85))
                                    .on_click(cx.listener(|this, _, _, cx| this.retry(cx))),
                            ),
                        )
                    }),
            )
    }

    pub(super) fn reading_pane(&self, cx: &mut Context<Self>) -> Div {
        let Some(row) = self.selected.and_then(|i| self.folder().rows().get(i)) else {
            return self.empty(if self.model.mode.startup_page {
                "Select an Inbox preview"
            } else {
                "Select a conversation"
            });
        };
        let Some(thread) = self.mail().thread(&row.id) else {
            return self.preview(row, cx);
        };
        let n = thread.items().len();
        let label = if n == 1 {
            "1 message".into()
        } else {
            format!("{n} messages")
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(self.reading_header(row, label))
            .when(
                thread.items().iter().any(|i| i.alternate_text().is_some()),
                |d| {
                    d.child(
                        line()
                            .px_6()
                            .h_9()
                            .flex_shrink_0()
                            .bg(rgb(self.colors.sidebar))
                            .child(
                                div()
                                    .id("body-format")
                                    .cursor_pointer()
                                    .text_sm()
                                    .text_color(rgb(self.colors.blue))
                                    .child(if self.expanded {
                                        "Show unique text · H"
                                    } else {
                                        "Show expanded text · H"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_text(cx))),
                            ),
                    )
                },
            )
            .when(thread.truncated || thread.unsupported > 0, |d| {
                let note = match (thread.truncated, thread.unsupported) {
                    (true, 0) => "Some messages or text were truncated.".into(),
                    (true, n) => format!("Truncated · {n} protected or unsupported"),
                    (false, n) => format!("{n} protected or unsupported"),
                };
                d.child(div().px_6().py_2().child(self.detail(note)))
            })
            .child(
                div()
                    .id("thread")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .px_6()
                    .when(n == 0, |d| {
                        d.child(
                            div()
                                .pt_5()
                                .child(self.detail("No readable messages returned.".into())),
                        )
                    })
                    .children(thread.items().iter().map(|item| self.message(thread, item)))
                    .when(!thread.failed().is_empty(), |d| {
                        if self.model.mode.access.items == Access::Unavailable {
                            return d.child(div().py_4().child(
                                self.detail("Additional message bodies are unavailable.".into()),
                            ));
                        }
                        d.children(thread.failed().iter().enumerate().map(|(index, id)| {
                            let action = Action::Retry(row.id.clone(), id.clone());
                            let label = thread
                                .items()
                                .iter()
                                .position(|i| &i.id == id)
                                .map(|i| format!("Message {} needs text.", i + 1))
                                .unwrap_or_else(|| "A message couldn’t load.".into());
                            line().justify_between().py_4().gap_2().child(label).child(
                                div()
                                    .id(("repair", index))
                                    .cursor_pointer()
                                    .rounded_md()
                                    .px_3()
                                    .py_2()
                                    .bg(rgb(self.colors.blue))
                                    .text_color(rgb(self.colors.surface))
                                    .child(if self.model.pending.as_ref() == Some(&action) {
                                        "Retrying…"
                                    } else {
                                        "Retry"
                                    })
                                    .hover(|s| s.opacity(0.85))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.request(action.clone(), cx)
                                    })),
                            )
                        }))
                    }),
            )
    }
}
