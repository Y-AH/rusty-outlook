//! Text editing in a session draft. Cursor and selection are UTF-8 byte offsets.
use super::*;
use gpui::{ClipboardItem, HighlightStyle, Keystroke, MouseDownEvent, StyledText, TextLayout};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(super) struct Editor {
    pub text: String,
    pub cursor: usize,
    pub anchor: usize,
    layout: Option<TextLayout>,
    scroll: ScrollHandle,
    follow: bool,
}

impl Editor {
    pub(super) fn new(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }

    fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    fn move_to(&mut self, position: usize, extend: bool) {
        self.cursor = self.text.floor_char_boundary(position.min(self.text.len()));
        if !extend {
            self.anchor = self.cursor;
        }
        self.follow = true;
    }

    pub(super) fn insert(&mut self, input: &str, multiline: bool) {
        let range = self.selection();
        let input = input.replace("\r\n", "\n").replace('\r', "\n");
        // Pasting multiple lines must never concatenate two addresses.
        let input = if multiline {
            input
        } else {
            input.replace(['\n', '\t'], " ")
        };
        let input: String = input
            .chars()
            .filter(|c| !c.is_control() || (multiline && *c == '\n'))
            .collect();
        let end = range.start + input.len();
        self.text.replace_range(range, &input);
        self.move_to(end, false);
    }

    pub(super) fn format_lines(&mut self, style: Format) {
        let range = self.selection();
        let start = self.text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let end = if !range.is_empty() && self.text[..range.end].ends_with('\n') {
            range.end - 1
        } else {
            self.text[range.end..]
                .find('\n')
                .map_or(self.text.len(), |i| i + range.end)
        };
        let formatted = self.text[start..end]
            .split('\n')
            .enumerate()
            .map(|(i, line)| match style {
                Format::Bullets => format!("• {line}"),
                Format::Number => format!("{}. {line}", i + 1),
                Format::Quote => format!("> {line}"),
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.anchor = start;
        self.cursor = end;
        self.insert(&formatted, true);
    }

    fn previous(&self) -> usize {
        self.text[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next(&self) -> usize {
        self.cursor
            + self.text[self.cursor..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }

    fn erase(&mut self, backwards: bool) {
        if self.selection().is_empty() {
            self.anchor = if backwards {
                self.previous()
            } else {
                self.next()
            };
        }
        self.insert("", true);
    }

    pub(super) fn edit(&mut self, key: &Keystroke, body: bool, cx: &mut Context<Reader>) {
        let extend = key.modifiers.shift;
        let selection = self.selection();
        if key.modifiers.control {
            match key.key.as_str() {
                "a" => {
                    self.anchor = 0;
                    self.move_to(self.text.len(), true);
                }
                "c" | "x" if !selection.is_empty() => {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.text[selection].to_owned(),
                    ));
                    if key.key == "x" {
                        self.insert("", body);
                    }
                }
                "v" => {
                    if let Some(input) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.insert(&input, body);
                    }
                }
                "home" => self.move_to(0, extend),
                "end" => self.move_to(self.text.len(), extend),
                _ => {}
            }
            return;
        }
        if key.modifiers.alt || key.modifiers.platform {
            return;
        }
        match key.key.as_str() {
            "home" => self.move_to(
                self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1),
                extend,
            ),
            "end" => self.move_to(
                self.text[self.cursor..]
                    .find('\n')
                    .map_or(self.text.len(), |i| i + self.cursor),
                extend,
            ),
            "left" => self.move_to(
                if extend || selection.is_empty() {
                    self.previous()
                } else {
                    selection.start
                },
                extend,
            ),
            "right" => self.move_to(
                if extend || selection.is_empty() {
                    self.next()
                } else {
                    selection.end
                },
                extend,
            ),
            "up" | "down" => {
                if let Some(layout) = self.layout.as_ref()
                    && let Some(mut point) = layout.position_for_index(self.cursor)
                {
                    point.y += px(if key.key == "up" { -11. } else { 33. });
                    self.move_to(
                        layout.index_for_position(point).unwrap_or_else(|i| i),
                        extend,
                    );
                }
            }
            "backspace" => self.erase(true),
            "delete" => self.erase(false),
            "enter" if body => self.insert("\n", body),
            "space" => self.insert(" ", body),
            _ => {
                if let Some(ch) = &key.key_char {
                    self.insert(ch, body);
                }
            }
        }
    }

    pub(super) fn render(
        &mut self,
        index: usize,
        active: bool,
        colors: Palette,
        cx: &mut Context<Reader>,
    ) -> impl IntoElement + use<> {
        let cursor = self.cursor;
        let highlights = (active && !self.selection().is_empty()).then(|| {
            (
                self.selection(),
                HighlightStyle {
                    background_color: Some(rgb(colors.wash).into()),
                    ..Default::default()
                },
            )
        });
        // A final space gives the caret a position even on an empty last line.
        let text = StyledText::new(format!("{} ", self.text)).with_highlights(highlights);
        let layout = text.layout().clone();
        let click = layout.clone();
        self.layout = Some(layout.clone());
        let scroll = self.scroll.clone();
        let follow = std::mem::take(&mut self.follow);
        div()
            .id(("edit", index))
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .line_height(px(22.))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    if let Some(draft) = this.composer.as_mut() {
                        draft.focus = index;
                        let position = click
                            .index_for_position(event.position)
                            .unwrap_or_else(|i| i);
                        draft.fields[index].move_to(position, event.modifiers.shift);
                        cx.notify();
                    }
                }),
            )
            .child(text)
            .when(active, |d| {
                d.child(
                    gpui::canvas(
                        |_, _, _| (),
                        move |_, _, window, _| {
                            if let Some(point) = layout.position_for_index(cursor) {
                                window.paint_quad(gpui::fill(
                                    Bounds::new(point, size(px(1.5), px(21.))),
                                    rgb(colors.blue),
                                ));
                                if follow {
                                    let bounds = scroll.bounds();
                                    let dy = (bounds.top() - point.y).max(px(0.))
                                        + (bounds.bottom() - point.y - px(22.)).min(px(0.));
                                    if dy != px(0.) {
                                        let mut offset = scroll.offset();
                                        offset.y += dy;
                                        scroll.set_offset(offset);
                                        window.on_next_frame(|window, _| window.refresh());
                                    }
                                }
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_formatting_stops_before_the_next_line_and_handles_an_empty_last_line() {
        let mut edit = Editor::new("one\ntwo\nthree\n".into());
        edit.move_to(8, true);
        edit.format_lines(Format::Number);
        assert_eq!(edit.text, "1. one\n2. two\nthree\n");
        edit.move_to(edit.text.len(), false);
        edit.format_lines(Format::Bullets);
        assert!(edit.text.ends_with("three\n• "));
    }

    #[test]
    fn edits_preserve_graphemes_and_line_boundaries() {
        let mut edit = Editor::default();
        edit.insert("A\r\nمَرْحَبًا👋🏽", true);
        edit.erase(true);
        assert_eq!(edit.text, "A\nمَرْحَبًا");
        edit.move_to(2, false);
        edit.erase(false);
        assert_eq!(edit.text, "A\nرْحَبًا");
        edit.move_to(0, true);
        edit.insert("Hi\n", false);
        assert_eq!(edit.text, "Hi رْحَبًا");
        assert_eq!(edit.cursor, 3);
    }
}
