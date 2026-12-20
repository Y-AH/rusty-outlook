//! A local filter over the active folder. No query leaves this process.
use super::*;

#[derive(Default)]
pub(super) struct Search {
    query: String,
    hits: Vec<usize>,
    cursor: usize,
    scroll: UniformListScrollHandle,
}

fn matches(mail: &Mailbox, query: &str) -> Vec<usize> {
    let Some(folder) = mail.active_folder() else {
        return Vec::new();
    };
    let needle = query.trim().to_lowercase();
    let contains = |value: &str| value.to_lowercase().contains(&needle);
    folder
        .rows()
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            (needle.is_empty()
                || contains(&row.sender)
                || contains(&row.subject)
                || contains(&row.preview)
                || mail.thread(&row.id).is_some_and(|thread| {
                    thread.items().iter().any(|item| {
                        item.sender.as_deref().is_some_and(contains)
                            || item.details.from.as_deref().is_some_and(contains)
                            || item
                                .details
                                .attachments
                                .iter()
                                .flatten()
                                .any(|file| contains(&file.name))
                            || match item.reading_text() {
                                ReadingText::Unique(s)
                                | ReadingText::Normalized(s)
                                | ReadingText::Preview(s) => contains(s),
                                ReadingText::Unavailable => false,
                            }
                    })
                }))
            .then_some(index)
        })
        .collect()
}

impl Reader {
    pub(super) fn update_search(&mut self) {
        if let Some(search) = &mut self.search
            && let Some(mail) = &self.model.mail
        {
            search.hits = matches(mail, &search.query);
            search.cursor = search.cursor.min(search.hits.len().saturating_sub(1));
        }
    }

    pub(super) fn toggle_search(&mut self, cx: &mut Context<Self>) {
        if self.writing() || self.model.mail.is_none() {
            return;
        }
        self.drawer = false;
        self.review_link = None;
        self.move_menu = None;
        self.batch.clear();
        self.search = self.search.is_none().then(Search::default);
        self.update_search();
        cx.notify();
    }

    pub(super) fn search_key(&mut self, key: &gpui::Keystroke, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else {
            return;
        };
        let mut input = None;
        match key.key.as_str() {
            "escape" => return self.toggle_search(cx),
            "enter" => {
                if let Some(index) = search.hits.get(search.cursor).copied() {
                    self.search = None;
                    self.select_row(index, cx);
                }
                return;
            }
            "up" | "down" => {
                search.cursor = if key.key == "up" {
                    search.cursor.saturating_sub(1)
                } else {
                    (search.cursor + 1).min(search.hits.len().saturating_sub(1))
                };
                search
                    .scroll
                    .scroll_to_item(search.cursor, ScrollStrategy::Nearest);
                cx.notify();
                return;
            }
            "backspace" => {
                search.query.pop();
            }
            "u" if key.modifiers.control => search.query.clear(),
            "v" if key.modifiers.control => input = cx.read_from_clipboard().and_then(|i| i.text()),
            _ if key.modifiers.control || key.modifiers.platform => return,
            "space" => input = Some(" ".into()),
            _ => input = key.key_char.clone(),
        }
        if let Some(text) = input {
            search.query.extend(
                text.chars()
                    .filter(|c| !c.is_control())
                    .take(128usize.saturating_sub(search.query.chars().count())),
            );
        }
        search.cursor = 0;
        search.scroll = UniformListScrollHandle::new();
        self.update_search();
        cx.notify();
    }

    pub(super) fn search_field(&self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let active = self.search.is_some();
        let value = self
            .search
            .as_ref()
            .map(|s| s.query.clone())
            .unwrap_or_default();
        line()
            .id("search")
            .cursor_pointer()
            .gap_2()
            .px_3()
            .h_8()
            .w(px(if self.compact { 160. } else { 290. }))
            .rounded_md()
            .bg(rgb(self.colors.sidebar))
            .border_1()
            .border_color(rgb(if active {
                self.colors.blue
            } else {
                self.colors.border
            }))
            .text_sm()
            .child(icon(
                "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0M15 15l6 6",
                self.colors.muted,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(rtl(&value), |d| d.text_right())
                    .when(value.is_empty(), |d| d.text_color(rgb(self.colors.muted)))
                    .child(if !value.is_empty() {
                        value
                    } else if active {
                        "Type to filter…".into()
                    } else if self.compact {
                        "Search".into()
                    } else {
                        "Search loaded mail · Ctrl+F".into()
                    }),
            )
            .when(active, |d| d.child("×"))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_search(cx)))
    }

    pub(super) fn search_results(&self, search: &Search, cx: &mut Context<Self>) -> Div {
        let list = uniform_list(
            "results",
            search.hits.len(),
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let Some(search) = &this.search else {
                    return vec![];
                };
                range
                    .filter_map(|i| {
                        Some(this.conversation_row(*search.hits.get(i)?, i == search.cursor, cx))
                    })
                    .collect()
            }),
        )
        .track_scroll(&search.scroll)
        .flex_1();
        self.list_pane()
            .child(
                self.header()
                    .px_4()
                    .child(div().truncate().child(folder_name(self.folder())))
                    .child(self.detail(match search.hits.len() {
                        1 => "1 match".into(),
                        n => format!("{n} matches"),
                    })),
            )
            .when(search.hits.is_empty(), |d| {
                d.child(self.empty("No matches in loaded mail"))
            })
            .when(!search.hits.is_empty(), |d| d.child(list))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_is_limited_to_the_active_folder_and_includes_cached_text() {
        let mail = crate::demo::mailbox(false);
        assert_eq!(matches(&mail, " DESIGN review "), vec![0]);
        assert!(matches(&mail, "Unlisted").is_empty());
        assert_eq!(matches(&mail, "Scans").len(), 0);
        assert_eq!(matches(&mail, "walkthrough"), vec![0]);
    }
}
