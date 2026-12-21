//! Native read-state commands. An opening gesture is the only trigger for
//! optional auto-read. A refresh or a background selection restore isn't one.
use super::*;
use outlook_core::FlagStatus;
use outlook_web::{FolderRole, MoveConversation, ReadScope, SetFlag, SetRead};

pub(super) struct MoveMenu {
    pub(super) conversation: ConversationId,
    destination: Option<FolderId>,
}

impl Reader {
    pub(super) fn writing(&self) -> bool {
        matches!(
            self.model.pending,
            Some(Action::Write(_) | Action::Draft(_) | Action::Transfer(_))
        )
    }

    fn can_change_read_state(&self) -> bool {
        self.config.is_none()
            && !self.model.mode.startup_page
            && self.model.mode.access.lists == Access::Verified
    }

    pub(super) fn mark_threads(&mut self, read: bool, cx: &mut Context<Self>) {
        let ids = if self.batch.is_empty() {
            self.selected_id().into_iter().collect()
        } else {
            self.batch.clone()
        };
        self.mark(ReadScope::Conversations(ids), read, cx);
    }

    fn mark_message(&mut self, item: outlook_core::ItemId, read: bool, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            self.mark(ReadScope::Message(id, item), read, cx);
        }
    }

    fn mark(&mut self, scope: ReadScope, read: bool, cx: &mut Context<Self>) {
        if self.model.pending.is_some() || !self.can_change_read_state() {
            return;
        }
        let change = SetRead { scope, read };
        if change.matches(self.mail()) {
            self.request(Action::Write(Mutation::SetRead(change)), cx);
        }
    }

    pub(super) fn toggle_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.can_change_read_state() || self.writing() {
            return;
        }
        let Some(row) = self.folder().rows().get(index) else {
            return;
        };
        let id = row.id.clone();
        self.cancel(cx);
        self.review_link = None;
        self.move_menu = None;
        if let Some(index) = self.batch.iter().position(|i| i == &id) {
            self.batch.remove(index);
        } else if self.batch.len() < SetRead::LIMIT {
            self.batch.push(id);
        }
        self.selected = None;
        self.body_scroll = ScrollHandle::new();
        cx.notify();
    }

    pub(super) fn batch_panel(&self, cx: &mut Context<Self>) -> Div {
        let n = self.batch.len();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .items_center()
            .justify_center()
            .gap_4()
            .child(format!("{n} selected in {}", folder_name(self.folder())))
            .child(self.detail(format!(
                "Ctrl+click to select up to {} conversations",
                SetRead::LIMIT
            )))
            .when(self.model.pending.is_none(), |d| {
                d.child(
                    line()
                        .gap_3()
                        .flex_wrap()
                        .child(self.read_button(
                            "batch-read",
                            "Mark read",
                            |this, cx| this.mark_threads(true, cx),
                            cx,
                        ))
                        .child(self.read_button(
                            "batch-unread",
                            "Mark unread",
                            |this, cx| this.mark_threads(false, cx),
                            cx,
                        ))
                        .child(
                            div()
                                .id("clear-batch")
                                .cursor_pointer()
                                .child("Clear")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.batch.clear();
                                    cx.notify();
                                })),
                        ),
                )
            })
    }

    pub(super) fn auto_mark(&mut self, cx: &mut Context<Self>) {
        if self.composing()
            || self.review_link.is_some()
            || !self.batch.is_empty()
            || !self.auto_read
            || self.search.is_some()
            || !self.can_change_read_state()
        {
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
            self.mark_message(item.id.clone(), true, cx);
        }
    }

    fn set_flag(&mut self, status: FlagStatus, cx: &mut Context<Self>) {
        if self.model.pending.is_some() || !self.can_change_read_state() {
            return;
        }
        if let Some(conversation) = self.selected_id() {
            self.request(
                Action::Write(Mutation::SetFlag(SetFlag {
                    conversation,
                    status,
                })),
                cx,
            );
        }
    }

    fn quick_move(&mut self, role: FolderRole, cx: &mut Context<Self>) {
        if self.model.pending.is_some() || !self.can_change_read_state() {
            return;
        }
        let Some(conversation) = self.selected_id() else {
            return;
        };
        let Some(destination) = self
            .model
            .mode
            .roles
            .iter()
            .find_map(|(id, r)| (*r == role && *id != self.folder().id).then(|| id.clone()))
        else {
            return;
        };
        self.move_menu = None;
        self.request(
            Action::Write(Mutation::Move(MoveConversation {
                conversation,
                destination,
                role,
            })),
            cx,
        );
    }

    pub(super) fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let Some(index) = self.selected else {
            return div();
        };
        let row = &self.folder().rows()[index];
        let unread = row.unread.is_unread_in_folder();
        let flag = row.flag;
        let can_move = self
            .model
            .mode
            .roles
            .get(&self.folder().id)
            .is_some_and(|r| !matches!(r, FolderRole::Other | FolderRole::Drafts));
        let has_archive = can_move
            && self
                .model
                .mode
                .roles
                .iter()
                .any(|(id, r)| *r == FolderRole::Archive && *id != self.folder().id);
        let has_deleted = can_move
            && self
                .model
                .mode
                .roles
                .iter()
                .any(|(id, r)| *r == FolderRole::Deleted && *id != self.folder().id);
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
                let next_flag = if flag == FlagStatus::Flagged {
                    FlagStatus::NotFlagged
                } else {
                    FlagStatus::Flagged
                };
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
                        .on_click(cx.listener(move |this, _, _, cx| this.mark_threads(unread, cx))),
                )
                .child(
                    div()
                        .id("flag-conversation")
                        .cursor_pointer()
                        .text_color(rgb(self.colors.blue))
                        .px_2()
                        .py_1()
                        .child(if flag == FlagStatus::Flagged {
                            "Unflag"
                        } else {
                            "Flag"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.set_flag(next_flag, cx))),
                )
                .when(flag == FlagStatus::Flagged, |d| {
                    d.child(
                        div()
                            .id("complete-flag")
                            .cursor_pointer()
                            .text_color(rgb(self.colors.blue))
                            .px_2()
                            .py_1()
                            .child("Complete")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_flag(FlagStatus::Complete, cx)
                            })),
                    )
                })
                .when(has_archive, |d| {
                    d.child(
                        div()
                            .id("quick-archive")
                            .cursor_pointer()
                            .text_color(rgb(self.colors.blue))
                            .px_2()
                            .py_1()
                            .child("Archive")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.quick_move(FolderRole::Archive, cx)
                            })),
                    )
                })
                .when(has_deleted, |d| {
                    d.child(
                        div()
                            .id("quick-delete")
                            .cursor_pointer()
                            .text_color(rgb(self.colors.blue))
                            .px_2()
                            .py_1()
                            .child("Delete")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.quick_move(FolderRole::Deleted, cx)
                            })),
                    )
                })
            })
            .when(self.model.pending.is_none() && can_move, |d| {
                d.child(
                    div()
                        .id("move")
                        .cursor_pointer()
                        .text_color(rgb(self.colors.blue))
                        .px_2()
                        .py_1()
                        .child("Move…")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.move_menu = if this.move_menu.is_some() {
                                None
                            } else {
                                this.selected_id().map(|conversation| MoveMenu {
                                    conversation,
                                    destination: None,
                                })
                            };
                            cx.notify();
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
                                this.mark_message(key.clone(), !read, cx)
                            })),
                    )
                },
            )
    }

    pub(super) fn show_toolbar(&self) -> bool {
        self.selected.is_some() && self.can_change_read_state()
    }
}

impl Reader {
    pub(super) fn move_picker(&self, menu: &MoveMenu, cx: &mut Context<Self>) -> Div {
        let panel = div()
            .px_5()
            .py_2()
            .bg(rgb(self.colors.sidebar))
            .flex_shrink_0()
            .text_sm();
        let roles = &self.model.mode.roles;
        if let Some(id) = &menu.destination {
            let Some(folder) = self.mail().folder(id) else {
                return panel;
            };
            let Some(&role) = roles.get(id) else {
                return panel;
            };
            let change = MoveConversation {
                conversation: menu.conversation.clone(),
                destination: id.clone(),
                role,
            };
            let label = format!(
                "Move this conversation from {} to {}?",
                folder_name(self.folder()),
                folder_name(folder)
            );
            return panel.child(label).child(
                line()
                    .gap_4()
                    .pt_2()
                    .when(self.model.pending.is_none(), |d| {
                        d.child(
                            div()
                                .id("confirm-move")
                                .cursor_pointer()
                                .text_color(rgb(self.colors.blue))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Move conversation")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.model.pending.is_none()
                                        && this.selected_id().as_ref() == Some(&change.conversation)
                                    {
                                        this.move_menu = None;
                                        this.request(
                                            Action::Write(Mutation::Move(change.clone())),
                                            cx,
                                        );
                                    }
                                })),
                        )
                    })
                    .child(
                        div()
                            .id("cancel-move")
                            .cursor_pointer()
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.move_menu = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        let mut folders = self.mail().folder_tree();
        folders.sort_by_key(
            |(index, _)| match roles.get(&self.mail().folders()[*index].id) {
                Some(FolderRole::Archive) => 0,
                Some(FolderRole::Deleted) => 1,
                Some(FolderRole::Inbox) => 2,
                _ => 3,
            },
        );
        let hover = self.colors.wash;
        panel.child(
            div()
                .id("destinations")
                .max_h(px(148.))
                .overflow_y_scroll()
                .children(folders.into_iter().filter_map(|(index, depth)| {
                    let folder = &self.mail().folders()[index];
                    let role = *roles.get(&folder.id)?;
                    if !role.destination() || self.folder().id == folder.id || folder.name.is_none()
                    {
                        return None;
                    }
                    let name = folder_name(folder);
                    let label = match role {
                        FolderRole::Deleted => format!("Delete · {name}"),
                        FolderRole::Inbox
                            if roles.get(&self.folder().id) == Some(&FolderRole::Deleted) =>
                        {
                            format!("Restore to {name}")
                        }
                        _ => name,
                    };
                    let id = folder.id.clone();
                    Some(
                        div()
                            .id(("destination", index))
                            .py_1()
                            .px_2()
                            .rounded_md()
                            .ml(px(depth.min(4) as f32 * 12.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(hover)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(menu) = &mut this.move_menu {
                                    menu.destination = Some(id.clone());
                                }
                                cx.notify();
                            })),
                    )
                })),
        )
    }
}
