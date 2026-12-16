use std::{cell::Cell, process::ExitCode, rc::Rc, time::SystemTime};

use gpui::{
    App, Bounds, Context, Decorations, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    ScrollHandle, ScrollStrategy, Svg, TitlebarOptions, UniformListScrollHandle, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, rgb, size, svg, uniform_list,
};
use outlook_core::{Conversation, Folder, Item, Mailbox, ReadingText};

use crate::{
    demo,
    live::{self, Model, Worker},
};
use outlook_web::State;

const INK: u32 = 0x1e2a3d;
const MUTED: u32 = 0x5a697c;
const BORDER: u32 = 0xdfe5ec;
const BLUE: u32 = 0x195dc4;
const WASH: u32 = 0xeaf2ff;
const SIDEBAR: u32 = 0xf5f7fa;
const WHITE: u32 = 0xffffff;

pub fn run(mail: Option<Mailbox>) -> ExitCode {
    if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!(
            "A graphical session is required. The terminal demo is available without the desktop feature."
        );
        return ExitCode::FAILURE;
    }
    let status = Rc::new(Cell::new(ExitCode::SUCCESS));
    let result = status.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1160.), px(740.)),
                cx,
            ))),
            window_min_size: Some(size(px(840.), px(480.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Rusty Outlook".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let open = cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                let connect = mail.is_none();
                let mut reader = Reader {
                    model: Model::new(mail),
                    worker: None,
                    focus,
                    selected: Some(0),
                    list_scroll: UniformListScrollHandle::new(),
                    body_scroll: ScrollHandle::new(),
                };
                if connect {
                    reader.connect(cx);
                }
                reader
            })
        });
        cx.spawn(async move |cx| {
            if let Err(error) = open.await {
                eprintln!("Could not open Rusty Outlook: {error}");
                result.set(ExitCode::FAILURE);
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
    status.get()
}

struct Reader {
    model: Model,
    worker: Option<Worker>,
    focus: FocusHandle,
    selected: Option<usize>,
    list_scroll: UniformListScrollHandle,
    body_scroll: ScrollHandle,
}

impl Reader {
    fn connect(&mut self, cx: &mut Context<Self>) {
        self.worker = None;
        self.model.reset(State::AwaitingInteraction);
        self.selected = None;
        self.list_scroll = UniformListScrollHandle::new();
        self.body_scroll = ScrollHandle::new();
        let generation = self.model.generation;
        let (worker, updates) = Worker::start();
        self.worker = Some(worker);
        cx.spawn(async move |this, cx| {
            while let Ok(update) = updates.recv().await {
                if this
                    .update(cx, |reader, cx| {
                        reader.model.apply(generation, update);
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

    fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.model.reset(State::SignedOut);
        self.selected = None;
        self.worker = None;
        if let Err(error) = outlook_web::sign_out() {
            self.model.reset(State::Failed(error));
        }
        cx.notify();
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

    fn more(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker
            && let Some(request) = self.model.page_request()
        {
            worker.request(request);
            cx.notify();
        }
    }

    fn select_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(mail) = self.model.mail.as_mut() else {
            return;
        };
        let Some(folder) = mail.folders().get(index) else {
            return;
        };
        let id = folder.id.clone();
        if mail.active_folder().is_some_and(|f| f.id == id) {
            return;
        }
        mail.select_folder(&id);
        self.model.page = None;
        self.list_scroll = UniformListScrollHandle::new();
        self.body_scroll.set_offset(Default::default());
        self.selected = None;
        if self.worker.is_none() {
            self.select_row(0, cx);
        } else if self.folder().rows().is_empty() {
            self.more(cx);
        }
        cx.notify();
    }

    fn select_row(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.model.mail.is_none() || self.folder().rows().get(index).is_none() {
            return;
        }
        self.selected = Some(index);
        self.list_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        self.body_scroll.set_offset(Default::default());
        if let Some(worker) = &self.worker
            && let Some(request) = self.model.thread_request(index)
        {
            worker.request(request);
        }
        cx.notify();
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        if self.worker.is_some() {
            return;
        }
        if let Some(index) = self.selected
            && let Some(row) = self.folder().rows().get(index)
            && self
                .mail()
                .thread(&row.id)
                .is_some_and(|t| !t.failed().is_empty())
        {
            let id = row.id.clone();
            demo::retry(self.model.mail.as_mut().unwrap().thread_mut(id));
            cx.notify();
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.control && key.key == "w" {
            window.remove_window();
            return;
        }
        if key.modifiers != Default::default() {
            return;
        }
        if self.model.mail.is_none() {
            if key.key == "enter" && self.model.state != Some(State::AwaitingInteraction) {
                self.connect(cx);
            }
            return;
        }
        let folders = self.mail().folders();
        let active = folders
            .iter()
            .position(|f| f.id == self.folder().id)
            .unwrap();
        match key.key.as_str() {
            "enter" if self.selected.is_none() => self.select_row(0, cx),
            "enter" => self.retry(cx),
            "pageup" | "pagedown" => {
                let mut offset = self.body_scroll.offset();
                let page = self.body_scroll.bounds().size.height * 0.9;
                offset.y += if key.key == "pageup" { page } else { -page };
                self.body_scroll.set_offset(offset);
                cx.notify();
            }
            "left" if active > 0 => self.select_folder(active - 1, cx),
            "right" if active + 1 < folders.len() => self.select_folder(active + 1, cx),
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

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let folders = self
            .mail()
            .folders()
            .iter()
            .enumerate()
            .map(|(index, folder)| {
                let active = folder.id == self.folder().id;
                let path = match folder.id.as_str() {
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
                    .when(
                        folder
                            .parent
                            .as_ref()
                            .is_some_and(|id| self.mail().folder(id).is_some()),
                        |d| d.ml_5(),
                    )
                    .cursor_pointer()
                    .when(active, |d| {
                        d.bg(rgb(0xdceaff))
                            .text_color(rgb(BLUE))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |d| d.hover(|s| s.bg(rgb(0xe9edf3))))
                    .child(icon(path, if active { BLUE } else { MUTED }))
                    .child(div().flex_1().truncate().child(folder_name(folder)))
                    .when_some(folder.unread.filter(|n| *n > 0), |d, count| {
                        d.child(
                            div()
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
            .w(px(198.))
            .flex_shrink_0()
            .bg(rgb(SIDEBAR))
            .border_r_1()
            .border_color(rgb(BORDER))
            .px_3()
            .gap_1()
            .child(
                line()
                    .h_16()
                    .px_3()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Folders"),
            )
            .child(
                div()
                    .id("folders")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .flex_1()
                    .overflow_y_scroll()
                    .children(folders),
            )
    }

    fn conversation_row(&self, index: usize, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let row = &self.folder().rows()[index];
        let unread = row.unread.is_unread_in_folder();
        let selected = self.selected == Some(index);
        let clip = "M8 12l6-6a3 3 0 0 1 4 4L9 19a4 4 0 0 1-6-6l9-9a6 6 0 0 1 8 8l-8 8";
        div()
            .id(("row", index))
            .cursor_pointer()
            .h(px(96.))
            .border_l_3()
            .border_color(rgb(if selected { BLUE } else { WHITE }))
            .bg(rgb(if selected { WASH } else { WHITE }))
            .when(!selected, |d| d.hover(|s| s.bg(rgb(SIDEBAR))))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .h_full()
                    .px_4()
                    .gap_1()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        line()
                            .gap_2()
                            .when(unread, |d| {
                                d.child(div().size_2().rounded_full().bg(rgb(BLUE)))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(row.sender.clone()),
                            )
                            .when(row.has_attachments, |d| d.child(icon(clip, MUTED).size_4()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(if unread { BLUE } else { MUTED }))
                                    .child(time_label(row)),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .when(unread, |d| {
                                d.font_weight(FontWeight::SEMIBOLD).text_color(rgb(BLUE))
                            })
                            .child(row.subject.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(row.preview.clone()),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.select_row(index, cx)))
    }

    fn conversations(&self, cx: &mut Context<Self>) -> Div {
        let folder = self.folder();
        let count = folder.rows().len();
        let list = uniform_list(
            "conversations",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| this.conversation_row(index, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.list_scroll)
        .flex_1();
        div()
            .flex()
            .flex_col()
            .w(px(322.))
            .flex_shrink_0()
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                header()
                    .px_5()
                    .child(div().truncate().child(folder_name(folder)))
                    .when_some(folder.unread, |d, n| d.child(detail(format!("{n} unread")))),
            )
            .when(count > 0, |d| d.child(list))
            .when(count == 0, |d| {
                d.child(empty(if self.model.page.is_some() {
                    "Loading conversations…"
                } else {
                    "This folder is empty"
                }))
            })
            .when(count > 0 && self.mail().next_page().is_some(), |d| {
                d.child(
                    line()
                        .id("more")
                        .h_10()
                        .justify_center()
                        .text_color(rgb(BLUE))
                        .cursor_pointer()
                        .child(if self.model.page.is_some() {
                            "Loading…"
                        } else {
                            "Load more"
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.more(cx))),
                )
            })
    }

    fn message(&self, item: &Item) -> Div {
        let sender = item.sender.as_deref().unwrap_or("Unknown sender");
        let folder = item.folder.as_ref().and_then(|id| self.mail().folder(id));
        let (text, note) = match item.reading_text() {
            ReadingText::Unique(text) | ReadingText::Normalized(text) => (text, None),
            ReadingText::Preview(text) => (text, Some("Preview only")),
            ReadingText::Unavailable => ("No plain text available.", None),
        };
        // Message content is always a GPUI text node. Only built-in icons use SVG.
        div()
            .flex()
            .flex_col()
            .gap_4()
            .py_6()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                line()
                    .gap_3()
                    .child(avatar(sender))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(sender.to_owned()),
                    )
                    .when_some(folder, |d, f| d.child(detail(folder_name(f)))),
            )
            .when_some(note, |d, label| d.child(detail(label.into())))
            .child(div().line_height(px(23.)).child(text.to_owned()))
    }

    fn reading_pane(&self, cx: &mut Context<Self>) -> Div {
        let Some(row) = self.selected.and_then(|i| self.folder().rows().get(i)) else {
            return empty("Select a conversation");
        };
        let Some(thread) = self.mail().thread(&row.id) else {
            return empty(if self.worker.is_some() {
                "Loading conversation…"
            } else {
                "This conversation is unavailable offline"
            });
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
            .child(
                header()
                    .px_6()
                    .child(div().truncate().child(row.subject.clone()))
                    .child(detail(label)),
            )
            .when_some(self.model.notes.get(&row.id), |d, note| {
                d.child(div().px_6().py_2().child(detail(note.clone())))
            })
            .child(
                div()
                    .id("thread")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .px_6()
                    .children(thread.items().iter().map(|item| self.message(item)))
                    .when(!thread.failed().is_empty(), |d| {
                        d.child(
                            line()
                                .justify_between()
                                .py_4()
                                .gap_2()
                                .child("A message couldn’t load.")
                                .child(
                                    div()
                                        .id("retry")
                                        .cursor_pointer()
                                        .rounded_md()
                                        .px_3()
                                        .py_2()
                                        .bg(rgb(BLUE))
                                        .text_color(rgb(WHITE))
                                        .child("Retry")
                                        .hover(|s| s.bg(rgb(0x154e9e)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.retry(cx);
                                        })),
                                ),
                        )
                    }),
            )
    }
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(WHITE))
            .text_color(rgb(INK))
            .font_family("Cantarell")
            .text_size(px(15.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(titlebar(window))
            .when(self.model.mail.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(self.sidebar(cx))
                        .child(self.conversations(cx))
                        .child(self.reading_pane(cx)),
                )
            })
            .when(self.model.mail.is_none(), |d| {
                let state = self.model.state.unwrap_or(State::SignedOut);
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .flex_1()
                        .px_6()
                        .gap_5()
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Microsoft account"),
                        )
                        .child(live::description(state))
                        .when(state != State::AwaitingInteraction, |d| {
                            d.child(
                                line()
                                    .id("connect")
                                    .cursor_pointer()
                                    .bg(rgb(BLUE))
                                    .text_color(rgb(WHITE))
                                    .rounded_md()
                                    .px_4()
                                    .py_2()
                                    .child("Sign in")
                                    .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                            )
                        }),
                )
            })
            .child(
                line()
                    .h_9()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .px_5()
                    .gap_5()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .bg(rgb(SIDEBAR))
                    .child(div().flex_1().truncate().child(match self.model.state {
                        None => "Offline demo".to_string(),
                        Some(State::Connected) => format!(
                            "{} · {} · UTC",
                            live::description(State::Connected),
                            self.model.address
                        ),
                        Some(_) => "Read only".to_string(),
                    }))
                    .when(self.model.mail.is_some(), |d| {
                        d.child("← →  Folders").child("↑ ↓  Conversations")
                    })
                    .when(
                        self.model.state.is_some_and(|s| s != State::SignedOut),
                        |d| {
                            d.child(
                                line()
                                    .id("sign-out")
                                    .cursor_pointer()
                                    .text_color(rgb(BLUE))
                                    .child("Sign out locally")
                                    .on_click(cx.listener(|this, _, _, cx| this.sign_out(cx))),
                            )
                        },
                    ),
            )
    }
}

fn titlebar(window: &Window) -> Div {
    let client = matches!(window.window_decorations(), Decorations::Client { .. });
    line()
        .h(px(54.))
        .flex_shrink_0()
        .border_b_1()
        .border_color(rgb(BORDER))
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
                        .child(icon("M3 5h18v14H3z M3 6l9 7 9-7", WHITE).size_5()),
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
                        .text_color(rgb(MUTED))
                        .child(icon(
                            "M12 3 4 6v6q0 5 8 9 8-4 8-9V6z M8 12l3 3 5-6",
                            0x247366,
                        ))
                        .child("Remote content blocked"),
                ),
        )
        .when(client, |d| {
            d.child(
                line()
                    .id("close")
                    .size_7()
                    .rounded_full()
                    .bg(rgb(SIDEBAR))
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(BORDER)))
                    .child(icon("M6 6l12 12 M6 18 18 6", INK))
                    .on_click(|_, window, _| window.remove_window()),
            )
        })
}

fn folder_name(folder: &Folder) -> String {
    folder
        .name
        .as_deref()
        .unwrap_or("Unnamed folder")
        .to_owned()
}

fn time_label(row: &Conversation) -> String {
    // Times are UTC. Historical messages can predate the Unix epoch.
    let seconds = row
        .received_at
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|t| t.as_secs() % 86400)
        .unwrap_or_else(|e| (86400 - e.duration().as_secs() % 86400) % 86400);
    format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60)
}

fn line() -> Div {
    div().flex().items_center()
}

fn header() -> Div {
    line()
        .h_16()
        .flex_shrink_0()
        .gap_3()
        .justify_between()
        .border_b_1()
        .border_color(rgb(BORDER))
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
}

fn detail(text: String) -> Div {
    div()
        .flex_shrink_0()
        .text_sm()
        .font_weight(FontWeight::NORMAL)
        .text_color(rgb(MUTED))
        .child(text)
}

fn empty(label: &'static str) -> Div {
    line()
        .flex_1()
        .justify_center()
        .text_color(rgb(MUTED))
        .child(label)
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
