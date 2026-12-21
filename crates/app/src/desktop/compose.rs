//! Native editor with one working copy per verified session.
mod editor;
mod mailbox;
use super::*;
use editor::Editor;
use outlook_core::{
    ItemId,
    compose::{Draft, Response, suggestion},
};
use std::path::PathBuf;

const LABELS: [&str; 5] = ["To", "Cc", "Bcc", "Subject", "Message"];
const BODY: usize = 4;

#[derive(Clone, Copy)]
enum Format {
    Bullets,
    Number,
    Quote,
}

pub(super) struct Composer {
    token: Rc<()>,
    state: mailbox::State,
    reference: Option<(Response, ItemId)>,
    fields: [Editor; 5],
    focus: usize,
    contacts: Vec<String>,
    files: Vec<PathBuf>,
    label_id: Option<String>,
    picker_failed: bool,
    picking: bool,
    open: bool,
    discard: bool,
}

impl Composer {
    fn new(draft: Draft, mail: &Mailbox, default_label: Option<String>) -> Self {
        let mut contacts = Vec::new();
        for (_, thread) in mail.threads() {
            for item in thread.items() {
                let details = &item.details;
                let targets = [&details.to, &details.cc, &details.reply_to]
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|p| p.address.as_ref());
                contacts.extend(
                    details
                        .from
                        .iter()
                        .chain(targets)
                        .filter(|a| suggestion(a))
                        .cloned(),
                );
            }
        }
        contacts.sort_by_cached_key(|a| a.to_ascii_lowercase());
        contacts.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        Self {
            token: Rc::new(()),
            state: Default::default(),
            reference: draft.reference,
            focus: if draft.to.is_empty() { 0 } else { BODY },
            fields: [draft.to, draft.cc, draft.bcc, draft.subject, draft.body].map(Editor::new),
            contacts,
            files: Vec::new(),
            label_id: default_label,
            picker_failed: false,
            picking: false,
            open: true,
            discard: false,
        }
    }

    fn suggestions(&self) -> Vec<String> {
        let field = &self.fields[self.focus];
        if self.focus > 2 || field.cursor != field.text.len() {
            return Vec::new();
        }
        let query = field
            .text
            .rsplit([';', ','])
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        self.contacts
            .iter()
            .filter(|address| address.to_ascii_lowercase().contains(&query))
            .take(3)
            .cloned()
            .collect()
    }

    fn choose(&mut self, address: &str) {
        let field = &mut self.fields[self.focus];
        field.anchor = field.text.rfind([';', ',']).map_or(0, |i| i + 1);
        field.cursor = field.text.len();
        let space = if field.anchor > 0 { " " } else { "" };
        field.insert(&format!("{space}{address}; "), false);
    }

    fn title(&self) -> &'static str {
        match self.reference {
            Some((Response::Reply, _)) => "Reply",
            Some((Response::ReplyAll, _)) => "Reply all",
            Some((Response::Forward, _)) => "Forward",
            None => "New mail",
        }
    }
}

impl Reader {
    pub(super) fn composing(&self) -> bool {
        self.composer.as_ref().is_some_and(|d| d.open)
    }

    pub(super) fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.writing() {
            return false;
        }
        if let Some(draft) = self.composer.as_mut() {
            if draft.may_close() {
                return true;
            }
            draft.open = true;
            draft.discard = true;
            self.account_menu = false;
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn start_mail(&mut self, cx: &mut Context<Self>) {
        if self.writing() || self.model.mail.is_none() {
            return;
        }
        if let Some(draft) = &mut self.composer {
            draft.open = true;
        } else {
            let default_label = self
                .model
                .mode
                .label_policy
                .as_ref()
                .and_then(|p| p.default_label_id.clone());
            self.composer = Some(Box::new(Composer::new(
                Draft::default(),
                self.mail(),
                default_label,
            )));
        }
        self.account_menu = false;
        self.search = None;
        self.review_link = None;
        self.move_menu = None;
        self.batch.clear();
        cx.notify();
    }

    fn respond(&mut self, key: &ItemId, kind: Response, cx: &mut Context<Self>) {
        if self.composer.is_some() || self.writing() {
            return;
        }
        let Some(row) = self.selected.and_then(|i| self.folder().rows().get(i)) else {
            return;
        };
        let Some(item) = self
            .mail()
            .thread(&row.id)
            .and_then(|t| t.items().iter().find(|item| &item.id == key))
        else {
            return;
        };
        if item.details.is_draft == Some(true) {
            return;
        }
        if let Some(draft) = Draft::respond(kind, item, &row.subject, &self.model.address) {
            let default_label = self
                .model
                .mode
                .label_policy
                .as_ref()
                .and_then(|p| p.default_label_id.clone());
            self.composer = Some(Box::new(Composer::new(draft, self.mail(), default_label)));
            self.account_menu = false;
            self.review_link = None;
            self.move_menu = None;
            cx.notify();
        }
    }

    pub(super) fn respond_to_first(&mut self, kind: Response, cx: &mut Context<Self>) {
        if let Some(key) = self
            .selected_id()
            .and_then(|id| self.mail().thread(&id))
            .and_then(|t| t.items().first())
            .map(|i| i.id.clone())
        {
            self.respond(&key, kind, cx);
        }
    }

    pub(super) fn responses(&self, item: &Item, index: usize, cx: &mut Context<Self>) -> Div {
        line()
            .gap_4()
            .text_sm()
            .text_color(rgb(self.colors.blue))
            .children(
                [
                    ("Reply", Response::Reply),
                    ("Reply all", Response::ReplyAll),
                    ("Forward", Response::Forward),
                ]
                .into_iter()
                .map(|(label, kind)| {
                    let key = item.id.clone();
                    div()
                        .id((label, index))
                        .cursor_pointer()
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| this.respond(&key, kind, cx)))
                }),
            )
    }

    fn attach(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.composer.as_mut() else {
            return;
        };
        if draft.picking {
            return;
        }
        draft.picking = true;
        cx.notify();
        let token = draft.token.clone();
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                let Some(draft) = this
                    .composer
                    .as_mut()
                    .filter(|d| Rc::ptr_eq(&d.token, &token))
                else {
                    return;
                };
                draft.picking = false;
                draft.picker_failed = false;
                match result {
                    Ok(Ok(Some(paths))) => {
                        for path in paths {
                            if !draft.files.contains(&path) {
                                draft.files.push(path);
                            }
                        }
                        this.upload_next(cx);
                    }
                    Ok(Ok(None)) => (),
                    _ => draft.picker_failed = true,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn compose_key(&mut self, key: &gpui::Keystroke, cx: &mut Context<Self>) {
        if key.key == "s" && key.modifiers.control {
            self.save_draft(cx);
            return;
        }
        if key.key == "escape" && !self.composer.as_ref().is_some_and(|d| d.discard) {
            self.hide_draft(cx);
            return;
        }
        if self.frozen() && key.key != "escape" {
            return;
        }
        let Some(draft) = self.composer.as_mut() else {
            return;
        };
        match key.key.as_str() {
            "escape" if draft.discard => draft.discard = false,
            "escape" => draft.open = false,
            _ if draft.discard => return,
            "tab" | "enter" if key.key == "tab" || draft.focus != BODY => {
                draft.focus =
                    (draft.focus + if key.modifiers.shift { BODY } else { 1 }) % LABELS.len();
            }
            _ => {
                let field = &mut draft.fields[draft.focus];
                let before = field.text.clone();
                field.edit(key, draft.focus == BODY, cx);
                if before != field.text {
                    self.changed(cx);
                }
            }
        }
        cx.notify();
    }

    fn format_buttons(colors: Palette, cx: &mut Context<Self>) -> [gpui::Stateful<Div>; 3] {
        [
            ("Bullets", Format::Bullets),
            ("Number", Format::Number),
            ("Quote", Format::Quote),
        ]
        .map(move |(label, format)| {
            div()
                .id(label)
                .cursor_pointer()
                .text_sm()
                .text_color(rgb(colors.blue))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(draft) = &mut this.composer {
                        draft.focus = BODY;
                        draft.fields[BODY].format_lines(format);
                        this.changed(cx);
                        cx.notify();
                    }
                }))
        })
    }

    pub(super) fn composition(&mut self, cx: &mut Context<Self>) -> Div {
        let colors = self.colors;
        let bar = self.draft_bar(cx);
        let label_bar = self.label_bar(cx);
        let saved_files = self.saved_files(cx);
        let busy = self.writing();
        let frozen = self.frozen();
        let draft = self.composer.as_mut().unwrap();
        let close = if draft.may_close() {
            "Close"
        } else {
            "Minimize"
        };
        let heading = draft.title();
        let suggestions = if frozen { vec![] } else { draft.suggestions() };
        let panel = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px_6()
            .py_3()
            .gap_2();
        if draft.discard {
            return panel
                .items_center()
                .justify_center()
                .gap_4()
                .child(self.discard_prompt())
                .child(
                    line()
                        .gap_4()
                        .child(self.read_button(
                            "keep",
                            "Keep editing",
                            |this, cx| {
                                this.composer.as_mut().unwrap().discard = false;
                                cx.notify();
                            },
                            cx,
                        ))
                        .child(self.read_button(
                            "discard",
                            self.discard_label(),
                            Self::discard_draft,
                            cx,
                        )),
                );
        }
        let panel = panel
            .child(
                line()
                    .gap_4()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1()
                            .child(heading),
                    )
                    .when(!self.compact && !frozen, |d| {
                        d.children(Self::format_buttons(colors, cx))
                    })
                    .when(!frozen && !busy && !draft.picking, |d| {
                        d.child(
                            div()
                                .id("attach")
                                .cursor_pointer()
                                .text_color(rgb(colors.blue))
                                .child("Attach file")
                                .on_click(cx.listener(|this, _, _, cx| this.attach(cx))),
                        )
                    })
                    .when(!busy, |d| {
                        d.child(div().id("hide").cursor_pointer().child(close).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.hide_draft(cx);
                            }),
                        ))
                        .child(
                            div()
                                .id("discard")
                                .cursor_pointer()
                                .child("Discard…")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.composer.as_mut().unwrap().discard = true;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(bar)
            .when_some(label_bar, |d, row| d.child(row))
            .child(saved_files)
            .when(self.compact && !frozen, |d| {
                d.child(line().gap_4().children(Self::format_buttons(colors, cx)))
            })
            .when(draft.picker_failed, |d| {
                d.child("Couldn’t open the file picker.")
            })
            .when(!draft.files.is_empty(), |d| {
                d.child(
                    div()
                        .id("attachments")
                        .max_h(px(68.))
                        .overflow_y_scroll()
                        .children(draft.files.iter().enumerate().map(|(i, p)| {
                            let name = p.file_name().unwrap_or_default().to_string_lossy();
                            line()
                                .text_sm()
                                .gap_3()
                                .child(div().flex_1().truncate().child(single_line(&name)))
                                .when(!busy, |r| {
                                    r.child(
                                        div()
                                            .id(("remove-file", i))
                                            .cursor_pointer()
                                            .child("Remove")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.composer.as_mut().unwrap().files.remove(i);
                                                cx.notify();
                                            })),
                                    )
                                })
                        })),
                )
            });
        let mut result = panel;
        for (index, field) in draft.fields.iter_mut().enumerate() {
            let active = draft.focus == index;
            result = result.child(
                line()
                    .gap_3()
                    .py_1()
                    .when(index == BODY, |d| d.flex_1().min_h_0().items_start())
                    .when(index != BODY, |d| d.h_9().flex_shrink_0())
                    .border_b_1()
                    .border_color(rgb(if active { colors.blue } else { colors.border }))
                    .child(
                        div()
                            .w_20()
                            .text_sm()
                            .text_color(rgb(colors.muted))
                            .child(LABELS[index]),
                    )
                    .child(field.render(index, active, colors, cx)),
            );
            if active && !suggestions.is_empty() {
                result = result.child(
                    line()
                        .pl_20()
                        .gap_3()
                        .text_sm()
                        .text_color(rgb(colors.blue))
                        .children(suggestions.iter().cloned().enumerate().map(|(i, address)| {
                            div()
                                .id(("address", i))
                                .truncate()
                                .cursor_pointer()
                                .child(address.clone())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.composer.as_mut().unwrap().choose(&address);
                                    this.changed(cx);
                                    cx.notify();
                                }))
                        })),
                );
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn responses_keep_the_item_reference_and_suggest_from_loaded_mail_only() {
        let mail = crate::demo::mailbox(false);
        let id = &mail.active_folder().unwrap().rows()[0].id;
        let mut item = mail.thread(id).unwrap().items()[0].clone();
        item.details.from = Some("maya@example.invalid".into());
        let reply = Draft::respond(
            Response::Reply,
            &item,
            "RE: Design\nreview",
            "alex@example.invalid",
        )
        .unwrap();
        assert_eq!(reply.subject, "RE: Design review");
        assert_eq!(reply.to, "maya@example.invalid");
        assert!(reply.bcc.is_empty() && reply.cc.is_empty());
        assert_eq!(reply.reference, Some((Response::Reply, item.id.clone())));
        assert!(reply.body.contains("> Hi Alex,"));
        let fwd = Draft::respond(
            Response::Forward,
            &item,
            "Design review",
            "alex@example.invalid",
        )
        .unwrap();
        assert!(fwd.to.is_empty());
        assert_eq!(fwd.subject, "Fw: Design review");
        let mut local = Composer::new(fwd, &mail, None);
        assert!(local.contacts.is_empty());
        local.contacts.push("maya@example.invalid".into());
        local.fields[0].insert("alex@example.invalid; may", false);
        assert_eq!(local.suggestions(), ["maya@example.invalid"]);
        local.choose("maya@example.invalid");
        assert_eq!(
            local.fields[0].text,
            "alex@example.invalid; maya@example.invalid; "
        );
    }
}
