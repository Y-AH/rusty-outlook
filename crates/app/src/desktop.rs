use std::{cell::Cell, collections::HashMap, process::ExitCode, rc::Rc, time::SystemTime};

use gpui::{
    App, Bounds, Context, Decorations, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    ScrollHandle, ScrollStrategy, Svg, TitlebarOptions, UniformListScrollHandle, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, rgb, size, svg, uniform_list,
};
use outlook_core::{Conversation, ConversationId, Folder, FolderId, Item, Mailbox, ReadingText};

use crate::{
    live::{self, Action, Model, Worker},
    synthetic::{Config, Scenario},
};
use outlook_web::{Access, State};

#[derive(Clone, Copy)]
struct Palette {
    ink: u32,
    muted: u32,
    border: u32,
    blue: u32,
    wash: u32,
    sidebar: u32,
    surface: u32,
    accent: u32,
}
const LIGHT: Palette = Palette {
    ink: 0x19263b,
    muted: 0x52647a,
    border: 0xdfe5ec,
    blue: 0x175bc2,
    wash: 0xe6f0ff,
    sidebar: 0xf5f7fa,
    surface: 0xffffff,
    accent: 0x187564,
};
const DARK: Palette = Palette {
    ink: 0xe7edf7,
    muted: 0xabc0d5,
    border: 0x354355,
    blue: 0x8fc0ff,
    wash: 0x203d61,
    sidebar: 0x141e2b,
    surface: 0x1a2534,
    accent: 0x75dac4,
};

pub fn run(config: Option<Config>) -> ExitCode {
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
            window_min_size: Some(size(px(680.), px(480.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Rusty Outlook".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let open = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);

                let mut reader = Reader {
                    colors: if matches!(
                        window.appearance(),
                        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                    ) {
                        DARK
                    } else {
                        LIGHT
                    },
                    compact: false,
                    drawer: false,
                    folder_scroll: ScrollHandle::new(),
                    model: Model::default(),
                    config,
                    positions: HashMap::new(),
                    signing_out: false,
                    worker: None,
                    focus,
                    selected: Some(0),
                    list_scroll: UniformListScrollHandle::new(),
                    body_scroll: ScrollHandle::new(),
                };
                reader.connect(cx);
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

struct Position {
    selected: Option<ConversationId>,
    list: UniformListScrollHandle,
    body: ScrollHandle,
}

struct Reader {
    colors: Palette,
    compact: bool,
    drawer: bool,
    folder_scroll: ScrollHandle,
    signing_out: bool,
    config: Option<Config>,
    positions: HashMap<FolderId, Position>,
    model: Model,
    worker: Option<Worker>,
    focus: FocusHandle,
    selected: Option<usize>,
    list_scroll: UniformListScrollHandle,
    body_scroll: ScrollHandle,
}

impl Reader {
    fn connect(&mut self, cx: &mut Context<Self>) {
        if self.signing_out {
            return;
        }
        if matches!(self.model.state, Some(State::Failed(_)))
            && let Some(config) = &mut self.config
        {
            config.scenario = Scenario::Ready;
        }
        self.worker = None;
        self.positions.clear();
        self.folder_scroll = ScrollHandle::new();
        self.model.reset(State::AwaitingInteraction);
        self.selected = None;
        self.list_scroll = UniformListScrollHandle::new();
        self.body_scroll = ScrollHandle::new();
        let generation = self.model.generation;
        let (worker, updates) = Worker::start(self.config);
        self.worker = Some(worker);
        cx.spawn(async move |this, cx| {
            while let Ok(update) = updates.recv().await {
                if this
                    .update(cx, |reader, cx| {
                        if reader.model.generation != generation {
                            return;
                        }
                        let first = reader.model.mail.is_none();
                        let selected = reader.selected_id();
                        reader.model.apply(generation, update);
                        if reader.model.mail.is_some() {
                            if first && reader.config.is_some() {
                                if reader
                                    .config
                                    .is_some_and(|c| c.scenario == Scenario::Partial)
                                {
                                    reader.select_row(2, cx);
                                } else {
                                    reader.select_row(0, cx);
                                }
                                if reader.config.is_some_and(|c| {
                                    matches!(
                                        c.scenario,
                                        Scenario::Slow | Scenario::Network | Scenario::Interrupted
                                    )
                                }) {
                                    reader.refresh(cx);
                                }
                            } else {
                                reader.restore_selection(selected);
                            }
                        }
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
        if self.signing_out || self.config.is_some() {
            return;
        }
        self.signing_out = true;
        self.model.reset(State::SignedOut);
        self.selected = None;
        self.positions.clear();
        self.folder_scroll = ScrollHandle::new();
        let worker = self.worker.take();
        let cleanup = cx.background_spawn(async move {
            drop(worker);
            outlook_web::sign_out()
        });
        cx.spawn(async move |this, cx| {
            let result = cleanup.await;
            let _ = this.update(cx, |this, cx| {
                this.signing_out = false;
                if let Err(error) = result {
                    this.model.reset(State::Failed(error));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn switch_demo(&mut self, cx: &mut Context<Self>) {
        if let Some(config) = &mut self.config {
            config.second = !config.second;
            config.scenario = Scenario::Ready;
            self.connect(cx);
        }
    }

    fn selected_id(&self) -> Option<ConversationId> {
        Some(
            self.model
                .mail
                .as_ref()?
                .active_folder()?
                .rows()
                .get(self.selected?)?
                .id
                .clone(),
        )
    }

    fn restore_selection(&mut self, id: Option<ConversationId>) {
        self.selected = id.and_then(|id| self.folder().rows().iter().position(|row| row.id == id));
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

    fn request(&mut self, action: Action, cx: &mut Context<Self>) {
        if !self.model.mode.permits(&action) {
            return;
        }
        if self.model.pending.as_ref() == Some(&action) {
            return;
        }
        if let Some(worker) = &self.worker {
            self.model.serial = worker.request(self.folder().id.clone(), action.clone());
            self.model.pending = Some(action);
            cx.notify();
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker
            && self.model.pending.take().is_some()
        {
            self.model.serial = worker.invalidate();
            self.model.status = "Cancelled · Last sync";
            cx.notify();
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.request(Action::Refresh(self.selected_id()), cx);
    }

    fn more(&mut self, cx: &mut Context<Self>) {
        if self.mail().next_page().is_some() {
            self.request(Action::More, cx);
        }
    }

    fn select_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.model.mode.startup_page {
            return;
        }
        self.drawer = false;
        cx.notify();
        let Some(folder) = self.mail().folders().get(index) else {
            return;
        };
        let id = folder.id.clone();
        if self.folder().id == id {
            return;
        }
        self.cancel(cx);
        self.positions.insert(
            self.folder().id.clone(),
            Position {
                selected: self.selected_id(),
                list: self.list_scroll.clone(),
                body: self.body_scroll.clone(),
            },
        );
        self.model.mail.as_mut().unwrap().select_folder(&id);
        self.selected = None;
        if let Some(saved) = self.positions.remove(&id) {
            self.list_scroll = saved.list;
            self.body_scroll = saved.body;
            self.restore_selection(saved.selected);
        } else {
            self.list_scroll = UniformListScrollHandle::new();
            self.body_scroll = ScrollHandle::new();
            if self.config.is_some() {
                self.select_row(0, cx);
            }
        }
        if self.folder().rows().is_empty() {
            self.more(cx);
        } else if let Some(index) = self.selected {
            self.select_row(index, cx);
        }
        cx.notify();
    }

    fn select_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.folder().rows().get(index) else {
            return;
        };
        let id = row.id.clone();
        if self.selected != Some(index) {
            self.body_scroll = ScrollHandle::new();
            if matches!(
                self.model.pending,
                Some(Action::Thread(_) | Action::Retry(..))
            ) {
                self.cancel(cx);
            }
        }
        self.selected = Some(index);
        self.list_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        if !self.model.mode.startup_page && self.mail().thread(&id).is_none() {
            self.request(Action::Thread(id), cx);
        }
        cx.notify();
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            let thread = self.mail().thread(&id);
            if let Some(item) = thread.and_then(|thread| thread.failed().first()) {
                self.request(Action::Retry(id, item.clone()), cx);
            } else if thread.is_none_or(|t| t.truncated) {
                self.request(Action::Thread(id), cx);
            }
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
        let folders = self.mail().folder_tree();
        let active = folders
            .iter()
            .position(|(index, _)| self.mail().folders()[*index].id == self.folder().id)
            .unwrap();
        match key.key.as_str() {
            "d" => self.theme(cx),
            "f9" if self.compact => {
                self.drawer = !self.drawer;
                cx.notify();
            }
            "f5" => self.refresh(cx),
            "f6" => self.switch_demo(cx),
            "f8" => self.request(Action::OpenInbox, cx),
            "escape" if self.drawer => {
                self.drawer = false;
                cx.notify();
            }
            "escape" => self.cancel(cx),
            "home" => self.select_row(0, cx),
            "end" => self.select_row(self.folder().rows().len().saturating_sub(1), cx),
            "enter" if self.selected.is_none() => self.select_row(0, cx),
            "enter" => self.retry(cx),
            "pageup" | "pagedown" => {
                let mut offset = self.body_scroll.offset();
                let page = self.body_scroll.bounds().size.height * 0.9;
                offset.y += if key.key == "pageup" { page } else { -page };
                self.body_scroll.set_offset(offset);
                cx.notify();
            }
            "left" if active > 0 => {
                self.select_folder(folders[active - 1].0, cx);
                self.folder_scroll.scroll_to_item(active - 1);
            }
            "right" if active + 1 < folders.len() => {
                self.select_folder(folders[active + 1].0, cx);
                self.folder_scroll.scroll_to_item(active + 1);
            }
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

    fn theme(&mut self, cx: &mut Context<Self>) {
        self.colors = if self.colors.surface == LIGHT.surface {
            DARK
        } else {
            LIGHT
        };
        cx.notify();
    }

    fn status(&self) -> String {
        let Some(mail) = &self.model.mail else {
            return "Read only".into();
        };
        let status = if self.model.pending.is_some() {
            "Syncing…"
        } else {
            self.model.status
        };
        let last = mail
            .synced_at
            .map(|t| format!(" · {} UTC", clock(t)))
            .unwrap_or_default();
        format!("{} · {status}{last}", self.model.address)
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let hover = self.colors.border;
        let folders = self.mail().folder_tree().into_iter().map(|(index, depth)| {
            let folder = &self.mail().folders()[index];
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
                .ml(px(depth.min(4) as f32 * 14.))
                .when(!self.model.mode.startup_page, |d| d.cursor_pointer())
                .when(active, |d| {
                    d.bg(rgb(self.colors.wash))
                        .text_color(rgb(self.colors.blue))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!active && !self.model.mode.startup_page, |d| {
                    d.hover(move |s| s.bg(rgb(hover)))
                })
                .when(!active && self.model.mode.startup_page, |d| {
                    d.text_color(rgb(self.colors.muted))
                })
                .child(icon(
                    path,
                    if active {
                        self.colors.blue
                    } else {
                        self.colors.muted
                    },
                ))
                .child(div().flex_1().truncate().child(folder_name(folder)))
                .when_some(folder.unread.filter(|n| *n > 0), |d, count| {
                    d.child(
                        div()
                            .rounded_full()
                            .px_2()
                            .bg(rgb(if active {
                                self.colors.surface
                            } else {
                                self.colors.wash
                            }))
                            .text_color(rgb(self.colors.blue))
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
            .bg(rgb(self.colors.sidebar))
            .border_r_1()
            .border_color(rgb(self.colors.border))
            .px_3()
            .gap_1()
            .child(
                line()
                    .h_16()
                    .px_3()
                    .text_sm()
                    .text_color(rgb(self.colors.muted))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if self.model.mode.startup_page {
                        "Folder counts"
                    } else {
                        "Folders"
                    }),
            )
            .child(
                div()
                    .id("folders")
                    .track_scroll(&self.folder_scroll)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .flex_1()
                    .overflow_y_scroll()
                    .children(folders),
            )
    }

    fn conversation_row(&self, index: usize, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let hover = self.colors.sidebar;
        let row = &self.folder().rows()[index];
        let unread = row.unread.is_unread_in_folder();
        let selected = self.selected == Some(index);
        let clip = "M8 12l6-6a3 3 0 0 1 4 4L9 19a4 4 0 0 1-6-6l9-9a6 6 0 0 1 8 8l-8 8";
        div()
            .id(("row", index))
            .cursor_pointer()
            .h(px(96.))
            .border_l_3()
            .border_color(rgb(if selected {
                self.colors.blue
            } else {
                self.colors.surface
            }))
            .bg(rgb(if selected {
                self.colors.wash
            } else {
                self.colors.surface
            }))
            .when(!selected, |d| d.hover(move |s| s.bg(rgb(hover))))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .h_full()
                    .px_4()
                    .gap_1()
                    .border_b_1()
                    .border_color(rgb(self.colors.border))
                    .child(
                        line()
                            .gap_2()
                            .when(unread, |d| {
                                d.child(div().size_2().rounded_full().bg(rgb(self.colors.blue)))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(row.sender.clone()),
                            )
                            .when(row.has_attachments, |d| {
                                d.child(icon(clip, self.colors.muted).size_4())
                            })
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(if unread {
                                        self.colors.blue
                                    } else {
                                        self.colors.muted
                                    }))
                                    .child(time_label(row, self.config.is_some())),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .when(unread, |d| {
                                d.font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(self.colors.blue))
                            })
                            .child(row.subject.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(rgb(self.colors.muted))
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
            .w(px(if self.compact { 275. } else { 322. }))
            .flex_shrink_0()
            .border_r_1()
            .border_color(rgb(self.colors.border))
            .child(
                self.header()
                    .px_5()
                    .child(div().truncate().child(folder_name(folder)))
                    .when_some(folder.unread, |d, n| {
                        d.child(self.detail(format!("{n} unread")))
                    }),
            )
            .when(count > 0, |d| d.child(list))
            .when(self.model.mode.startup_page, |d| {
                let available = self.model.mode.permits(&Action::OpenInbox);
                d.child(
                    line()
                        .id("open-inbox")
                        .h_10()
                        .flex_shrink_0()
                        .justify_center()
                        .border_t_1()
                        .border_color(rgb(self.colors.border))
                        .text_sm()
                        .text_color(rgb(self.colors.muted))
                        .when(available, |d| {
                            d.cursor_pointer()
                                .text_color(rgb(self.colors.blue))
                                .on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.request(Action::OpenInbox, cx)
                                    }),
                                )
                        })
                        .child(if !available {
                            "Initial Inbox page only"
                        } else if self.model.pending == Some(Action::OpenInbox) {
                            "Checking Inbox access…"
                        } else {
                            "Try full Inbox · F8"
                        }),
                )
            })
            .when(count == 0, |d| {
                d.child(self.empty(if self.model.pending == Some(Action::More) {
                    "Loading conversations…"
                } else if self.mail().next_page().is_some() {
                    "Folder unavailable · F5 to retry"
                } else {
                    "This folder is empty"
                }))
            })
            .when(
                count > 0 && !self.model.mode.startup_page && self.mail().next_page().is_some(),
                |d| {
                    d.child(
                        line()
                            .id("more")
                            .h_10()
                            .justify_center()
                            .text_color(rgb(self.colors.blue))
                            .cursor_pointer()
                            .child(if self.model.pending == Some(Action::More) {
                                "Loading…"
                            } else {
                                "Load more"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.more(cx))),
                    )
                },
            )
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
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(sender.to_owned()),
                    )
                    .when_some(folder, |d, f| d.child(self.detail(folder_name(f)))),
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

    fn preview(&self, row: &Conversation, cx: &mut Context<Self>) -> Div {
        let pending = self.model.pending == Some(Action::Thread(row.id.clone()));
        let denied = self.model.mode.access.threads == Access::Unavailable;
        let when = jiff::Timestamp::try_from(row.received_at)
            .map(|t| t.strftime("%Y-%m-%d · %H:%M UTC").to_string())
            .unwrap_or_default();
        let when = if self.config.is_some() {
            format!("{} UTC", clock(row.received_at))
        } else {
            when
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(
                self.header()
                    .px_6()
                    .child(div().truncate().child(row.subject.clone()))
                    .child(self.detail("Preview only".into())),
            )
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
                        line().gap_3().child(avatar(&row.sender)).child(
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
                            .line_height(px(23.))
                            .when(rtl(&row.preview), |d| d.text_right())
                            .child(if row.preview.trim().is_empty() {
                                "No preview available.".to_owned()
                            } else {
                                row.preview.clone()
                            }),
                    )
                    .when(row.has_attachments, |d| {
                        d.child(self.detail("Attachments unavailable".into()))
                    })
                    .child(
                        div()
                            .border_t_1()
                            .border_color(rgb(self.colors.border))
                            .pt_4()
                            .child(
                                self.detail(
                                    if denied {
                                        "Full conversations are unavailable in this session."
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
                            line().child(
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

    fn reading_pane(&self, cx: &mut Context<Self>) -> Div {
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
            .child(
                self.header()
                    .px_6()
                    .child(div().truncate().child(row.subject.clone()))
                    .child(self.detail(label)),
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
                    .children(thread.items().iter().map(|item| self.message(item)))
                    .when(!thread.failed().is_empty(), |d| {
                        if self.model.mode.access.items == Access::Unavailable {
                            return d.child(div().py_4().child(
                                self.detail("Additional message bodies are unavailable.".into()),
                            ));
                        }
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
                                        .bg(rgb(self.colors.blue))
                                        .text_color(rgb(self.colors.surface))
                                        .child("Retry")
                                        .hover(|s| s.opacity(0.85))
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
        self.compact = window.viewport_size().width < px(940.);
        if !self.compact {
            self.drawer = false;
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(self.colors.surface))
            .text_color(rgb(self.colors.ink))
            .font_family("Cantarell")
            .text_size(px(15.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(self.titlebar(window, cx))
            .when(self.model.mail.is_some(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .when(!self.compact || self.drawer, |d| d.child(self.sidebar(cx)))
                        .when(!self.compact || !self.drawer, |d| {
                            d.child(self.conversations(cx))
                        })
                        .child(self.reading_pane(cx)),
                )
            })
            .when(self.model.mail.is_none(), |d| {
                let state = self.model.state.unwrap_or(State::SignedOut);
                let unauthorized = state == State::Failed(outlook_web::Error::StartupUnauthorized);
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .flex_1()
                        .px_6()
                        .gap_5()
                        .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(
                            if unauthorized {
                                "Mailbox access unavailable"
                            } else if self.config.is_some() {
                                "Synthetic mailbox"
                            } else {
                                "Microsoft account"
                            },
                        ))
                        .child(if self.signing_out {
                            "Signing out…"
                        } else if !self.model.status.is_empty() {
                            self.model.status
                        } else if self.config.is_some() && !unauthorized {
                            match state {
                                State::Failed(outlook_web::Error::Expired) => {
                                    "Simulated session expiry. Retry to reopen the demo."
                                }
                                State::Failed(outlook_web::Error::AccessDenied) => {
                                    "Simulated access denial. No mail is available until retry."
                                }
                                State::AwaitingInteraction => "Loading synthetic mail…",
                                _ => "Synthetic mailbox unavailable.",
                            }
                        } else {
                            live::description(state)
                        })
                        .when(unauthorized, |d| {
                            d.child(div().text_sm().text_color(rgb(self.colors.muted)).child(
                                if self.config.is_some() {
                                    "Simulated startup failure. No browser was opened."
                                } else {
                                    "The reader closed the sign-in window. No mailbox was verified."
                                },
                            ))
                        })
                        .when(
                            !self.signing_out && state != State::AwaitingInteraction,
                            |d| {
                                d.child(
                                    line()
                                        .id("connect")
                                        .cursor_pointer()
                                        .bg(rgb(self.colors.blue))
                                        .text_color(rgb(self.colors.surface))
                                        .rounded_md()
                                        .px_4()
                                        .py_2()
                                        .child(if self.config.is_some() {
                                            "Retry demo"
                                        } else if unauthorized {
                                            "Retry connection"
                                        } else {
                                            "Sign in"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| this.connect(cx))),
                                )
                            },
                        ),
                )
            })
            .child(
                line()
                    .h_9()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(rgb(self.colors.border))
                    .px_5()
                    .gap_5()
                    .text_sm()
                    .text_color(rgb(self.colors.muted))
                    .bg(rgb(self.colors.sidebar))
                    .child(div().flex_1().truncate().child(self.status()))
                    .when(self.model.mail.is_some(), |d| {
                        d.child(
                            line()
                                .id("refresh")
                                .cursor_pointer()
                                .text_color(rgb(self.colors.blue))
                                .child(if self.model.pending.is_some() {
                                    "Cancel · Esc"
                                } else {
                                    "Refresh · F5"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.model.pending.is_some() {
                                        this.cancel(cx)
                                    } else {
                                        this.refresh(cx)
                                    }
                                })),
                        )
                    })
                    .when(self.config.is_some(), |d| {
                        d.child(
                            line()
                                .id("switch")
                                .cursor_pointer()
                                .text_color(rgb(self.colors.blue))
                                .child("Switch demo · F6")
                                .on_click(cx.listener(|this, _, _, cx| this.switch_demo(cx))),
                        )
                    })
                    .when(
                        self.config.is_none()
                            && self.model.state.is_some_and(|s| s != State::SignedOut),
                        |d| {
                            d.child(
                                line()
                                    .id("sign-out")
                                    .cursor_pointer()
                                    .text_color(rgb(self.colors.blue))
                                    .child("Sign out locally")
                                    .on_click(cx.listener(|this, _, _, cx| this.sign_out(cx))),
                            )
                        },
                    ),
            )
    }
}

impl Reader {
    fn titlebar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let hover = self.colors.border;
        let client = matches!(window.window_decorations(), Decorations::Client { .. });
        line()
            .h(px(54.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(self.colors.border))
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
                            .child(icon("M3 5h18v14H3z M3 6l9 7 9-7", 0xffffff).size_5()),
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
                            .text_color(rgb(self.colors.muted))
                            .child(icon(
                                "M12 3 4 6v6q0 5 8 9 8-4 8-9V6z M8 12l3 3 5-6",
                                self.colors.accent,
                            ))
                            .child("Remote content blocked"),
                    ),
            )
            .when(self.compact && self.model.mail.is_some(), |d| {
                d.child(
                    line()
                        .id("drawer")
                        .cursor_pointer()
                        .rounded_md()
                        .bg(rgb(self.colors.wash))
                        .text_color(rgb(self.colors.blue))
                        .text_sm()
                        .px_3()
                        .py_1()
                        .child(if self.drawer {
                            "List · F9"
                        } else {
                            "Folders · F9"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.drawer = !this.drawer;
                            cx.notify();
                        })),
                )
            })
            .child(
                line()
                    .id("theme")
                    .cursor_pointer()
                    .rounded_md()
                    .bg(rgb(self.colors.sidebar))
                    .text_sm()
                    .px_3()
                    .py_1()
                    .child(if self.colors.surface == LIGHT.surface {
                        "Dark · D"
                    } else {
                        "Light · D"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.theme(cx))),
            )
            .when(client, |d| {
                d.child(
                    line()
                        .id("close")
                        .size_7()
                        .rounded_full()
                        .bg(rgb(self.colors.sidebar))
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(hover)))
                        .child(icon("M6 6l12 12 M6 18 18 6", self.colors.ink))
                        .on_click(|_, window, _| window.remove_window()),
                )
            })
    }
}

fn rtl(text: &str) -> bool {
    unicode_bidi::get_base_direction(text) == unicode_bidi::Direction::Rtl
}

fn folder_name(folder: &Folder) -> String {
    folder
        .name
        .as_deref()
        .unwrap_or("Unnamed folder")
        .to_owned()
}

fn time_label(row: &Conversation, demo: bool) -> String {
    if demo {
        return clock(row.received_at);
    }
    let Ok(time) = jiff::Timestamp::try_from(row.received_at) else {
        return "—".into();
    };
    let today = jiff::Timestamp::now().strftime("%F").to_string();
    let format = if time.strftime("%F").to_string() == today {
        "%H:%M"
    } else {
        "%Y-%m-%d"
    };
    time.strftime(format).to_string()
}

fn clock(time: SystemTime) -> String {
    let seconds = time
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|t| t.as_secs() % 86400)
        .unwrap_or_else(|e| (86400 - e.duration().as_secs() % 86400) % 86400);
    format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60)
}

fn line() -> Div {
    div().flex().items_center()
}

impl Reader {
    fn header(&self) -> Div {
        line()
            .h_16()
            .flex_shrink_0()
            .gap_3()
            .justify_between()
            .border_b_1()
            .border_color(rgb(self.colors.border))
            .text_xl()
            .font_weight(FontWeight::SEMIBOLD)
    }

    fn detail(&self, text: String) -> Div {
        div()
            .flex_shrink_0()
            .text_sm()
            .font_weight(FontWeight::NORMAL)
            .text_color(rgb(self.colors.muted))
            .child(text)
    }

    fn empty(&self, label: &'static str) -> Div {
        line()
            .flex_1()
            .justify_center()
            .text_color(rgb(self.colors.muted))
            .child(label)
    }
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
