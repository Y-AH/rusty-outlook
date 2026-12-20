//! Native read-state commands. An opening gesture is the only trigger for
//! optional auto-read. A refresh or a background selection restore isn't one.
use super::*;
use outlook_web::{ReadScope, SetRead};

impl Reader {
    pub(super) fn writing(&self) -> bool {
        matches!(self.model.pending, Some(Action::SetRead(_)))
    }

    fn can_change_read_state(&self) -> bool {
        self.config.is_none()
            && !self.model.mode.startup_page
            && self.model.mode.access.lists == Access::Verified
    }

    pub(super) fn mark(&mut self, scope: ReadScope, read: bool, cx: &mut Context<Self>) {
        if self.model.pending.is_some() || !self.can_change_read_state() {
            return;
        }
        let Some(conversation) = self.selected_id() else {
            return;
        };
        let change = SetRead {
            conversation,
            scope,
            read,
        };
        if change.matches(self.mail()) {
            self.request(Action::SetRead(change), cx);
        }
    }

    pub(super) fn auto_mark(&mut self, cx: &mut Context<Self>) {
        if !self.auto_read || !self.can_change_read_state() {
            return;
        }
        let Some(id) = self.selected_id() else { return };
        let Some(item) = self
            .mail()
            .thread(&id)
            .and_then(|thread| thread.items().first())
        else {
            return;
        };
        if item.details.is_read == Some(false)
            && item.folder.as_ref() == Some(&self.folder().id)
            && matches!(
                item.reading_text(),
                ReadingText::Unique(_) | ReadingText::Normalized(_)
            )
        {
            self.mark(ReadScope::Message(item.id.clone()), true, cx);
        }
    }

    pub(super) fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let Some(index) = self.selected else {
            return div();
        };
        let row = &self.folder().rows()[index];
        let unread = row.unread.is_unread_in_folder();
        line()
            .px_5()
            .min_h_10()
            .py_1()
            .flex_wrap()
            .gap_2()
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(self.colors.border))
            .bg(rgb(self.colors.sidebar))
            .text_sm()
            .child(
                div()
                    .truncate()
                    .min_w(px(128.))
                    .flex_1()
                    .child(format!("Conversation in {}", folder_name(self.folder()))),
            )
            .when(self.model.pending.is_none(), |d| {
                d.child(
                    div()
                        .id("read-conversation")
                        .rounded_md()
                        .px_3()
                        .py_1()
                        .bg(rgb(self.colors.wash))
                        .text_color(rgb(self.colors.blue))
                        .cursor_pointer()
                        .child(if unread {
                            "Mark thread read"
                        } else {
                            "Mark thread unread"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.mark(ReadScope::ConversationInFolder, unread, cx)
                        })),
                )
            })
            .when(self.writing(), |d| d.child("Updating…"))
    }

    pub(super) fn message_action(&self, index: usize, item: &Item, cx: &mut Context<Self>) -> Div {
        let Some(read) = item.details.is_read else {
            return div();
        };
        let key = item.id.clone();
        line()
            .gap_2()
            .text_sm()
            .when(!read, |d| {
                d.child(div().text_color(rgb(self.colors.blue)).child("Unread"))
            })
            .when(
                self.can_change_read_state()
                    && self.model.pending.is_none()
                    && self.model.mode.access.items != Access::Unavailable
                    && item.details.is_draft == Some(false)
                    && item.folder.as_ref() == Some(&self.folder().id),
                |d| {
                    d.child(
                        div()
                            .id(("message-state", index))
                            .cursor_pointer()
                            .text_color(rgb(self.colors.blue))
                            .child(if read {
                                "Mark message unread"
                            } else {
                                "Mark message read"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mark(ReadScope::Message(key.clone()), !read, cx)
                            })),
                    )
                },
            )
    }

    pub(super) fn show_toolbar(&self) -> bool {
        self.selected.is_some() && self.can_change_read_state()
    }
}
