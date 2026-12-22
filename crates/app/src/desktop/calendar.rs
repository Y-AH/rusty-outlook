//! Native calendar view: 14-day agenda, event inspection, RSVP and personal
//! event creation backed by `outlook_web::CalendarCommand`.

use super::*;
use outlook_core::calendar::{
    CalendarEvent, CalendarFolder, EventResponse, NewCalendarEvent, Rsvp,
};
use outlook_web::{CalendarCommand, CalendarResult};

const FIELD_LABELS: [&str; 5] = [
    "Title",
    "Date (YYYY-MM-DD)",
    "Start (HH:MM UTC)",
    "End (HH:MM UTC)",
    "Location",
];

#[derive(Default)]
pub(super) struct CalendarState {
    pub(super) open: bool,
    pub(super) week_offset: i64,
    pub(super) folders: Vec<CalendarFolder>,
    pub(super) events: Vec<CalendarEvent>,
    pub(super) selected: Option<usize>,
    pub(super) creating: bool,
    pub(super) fields: [String; 5],
    pub(super) focus: usize,
    pub(super) status: Option<&'static str>,
}

impl CalendarState {
    fn default_fields() -> [String; 5] {
        let today = jiff::Zoned::now().date().to_string();
        [
            String::new(),
            today,
            "10:00".into(),
            "10:30".into(),
            String::new(),
        ]
    }

    fn range(&self) -> (String, String) {
        let start_date = jiff::Zoned::now()
            .date()
            .checked_add(jiff::Span::new().days(self.week_offset * 7))
            .unwrap_or_else(|_| jiff::Zoned::now().date());
        let end_date = start_date
            .checked_add(jiff::Span::new().days(13))
            .unwrap_or(start_date);
        (
            format!("{start_date}T00:00:00.000"),
            format!("{end_date}T23:59:59.999"),
        )
    }
}

fn response_label(resp: EventResponse, cancelled: bool) -> &'static str {
    if cancelled {
        return "Cancelled";
    }
    match resp {
        EventResponse::Organizer => "Organizer",
        EventResponse::Accept => "Accepted",
        EventResponse::Tentative => "Tentative",
        EventResponse::Decline => "Declined",
        EventResponse::NoResponseReceived => "Needs response",
        EventResponse::Unknown => "",
    }
}

impl Reader {
    pub(super) fn toggle_calendar(&mut self, cx: &mut Context<Self>) {
        if self.writing() || self.model.mail.is_none() {
            return;
        }
        self.calendar.open = !self.calendar.open;
        self.calendar.creating = false;
        self.account_menu = false;
        self.move_menu = None;
        self.review_link = None;
        if self.calendar.open {
            self.load_calendar(cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn load_calendar(&mut self, cx: &mut Context<Self>) {
        let (start, end) = self.calendar.range();
        self.calendar.status = Some("Loading calendar…");
        self.request(
            Action::Calendar(Arc::new(CalendarCommand::LoadRange { start, end })),
            cx,
        );
    }

    pub(super) fn finish_calendar(&mut self, result: CalendarResult, cx: &mut Context<Self>) {
        self.model.pending = None;
        match result {
            CalendarResult::Loaded { folders, events } => {
                self.calendar.folders = folders;
                self.calendar.events = events;
                self.calendar.selected = (!self.calendar.events.is_empty()).then_some(0);
                self.calendar.status = None;
            }
            CalendarResult::Responded => {
                self.calendar.status = Some(if self.config.is_some() {
                    "Demo response recorded"
                } else {
                    "Response sent"
                });
                self.load_calendar(cx);
                return;
            }
            CalendarResult::Created(_) => {
                self.calendar.creating = false;
                self.calendar.status = Some("Event created");
                self.load_calendar(cx);
                return;
            }
        }
        cx.notify();
    }

    pub(super) fn calendar_key(&mut self, key: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.calendar.open {
            return false;
        }
        if !self.calendar.creating {
            match key.key.as_str() {
                "escape" => {
                    self.calendar.open = false;
                    cx.notify();
                    return true;
                }
                "f5" => {
                    self.load_calendar(cx);
                    return true;
                }
                "up" => {
                    if let Some(i) = self.calendar.selected.and_then(|i| i.checked_sub(1)) {
                        self.calendar.selected = Some(i);
                        cx.notify();
                    }
                    return true;
                }
                "down" => {
                    let next = self.calendar.selected.map_or(0, |i| i + 1);
                    if next < self.calendar.events.len() {
                        self.calendar.selected = Some(next);
                        cx.notify();
                    }
                    return true;
                }
                _ => return false,
            }
        }
        match key.key.as_str() {
            "escape" => {
                self.calendar.creating = false;
                self.calendar.status = None;
            }
            "tab" => {
                let delta = if key.modifiers.shift { 4 } else { 1 };
                self.calendar.focus = (self.calendar.focus + delta) % FIELD_LABELS.len();
            }
            "backspace" => {
                self.calendar.fields[self.calendar.focus].pop();
            }
            "enter" => {
                self.submit_calendar_event(cx);
                return true;
            }
            _ => {
                if !key.modifiers.control
                    && !key.modifiers.alt
                    && let Some(ch) = &key.key_char
                    && !ch.chars().any(char::is_control)
                {
                    self.calendar.fields[self.calendar.focus].push_str(ch);
                }
            }
        }
        cx.notify();
        true
    }

    fn submit_calendar_event(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.calendar.folders.first() else {
            self.calendar.status = Some("Calendar folder unavailable");
            cx.notify();
            return;
        };
        let [title, date, start_hm, end_hm, location] = &self.calendar.fields;
        let event = NewCalendarEvent {
            folder_id: folder.id.clone(),
            subject: title.trim().to_owned(),
            start: format!("{}T{}:00", date.trim(), start_hm.trim()),
            end: format!("{}T{}:00", date.trim(), end_hm.trim()),
            location: location.trim().to_owned(),
            body: String::new(),
        };
        if !event.valid() {
            self.calendar.status =
                Some("Enter a title, YYYY-MM-DD date, and valid Start/End times");
            cx.notify();
            return;
        }
        self.calendar.status = Some("Creating event…");
        self.request(
            Action::Calendar(Arc::new(CalendarCommand::Create(event))),
            cx,
        );
    }

    pub(super) fn calendar_view(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.colors;
        let (start, end) = self.calendar.range();
        let range_label = format!("{} → {}", &start[..10], &end[..10]);
        let list_pane = div()
            .flex()
            .flex_col()
            .w(px(380.))
            .flex_shrink_0()
            .border_r_1()
            .border_color(rgb(colors.border))
            .bg(rgb(colors.surface))
            .child(
                line()
                    .px_4()
                    .h_12()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(colors.border))
                    .text_sm()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(range_label),
                    )
                    .child(self.read_button(
                        "cal-prev",
                        "←",
                        |this, cx| {
                            this.calendar.week_offset -= 1;
                            this.load_calendar(cx);
                        },
                        cx,
                    ))
                    .child(self.read_button(
                        "cal-today",
                        "Today",
                        |this, cx| {
                            this.calendar.week_offset = 0;
                            this.load_calendar(cx);
                        },
                        cx,
                    ))
                    .child(self.read_button(
                        "cal-next",
                        "→",
                        |this, cx| {
                            this.calendar.week_offset += 1;
                            this.load_calendar(cx);
                        },
                        cx,
                    )),
            )
            .child(
                line()
                    .px_4()
                    .py_2()
                    .gap_3()
                    .border_b_1()
                    .border_color(rgb(colors.border))
                    .text_sm()
                    .child(self.read_button(
                        "cal-new",
                        if self.calendar.creating {
                            "Cancel new"
                        } else {
                            "+ New event"
                        },
                        |this, cx| {
                            this.calendar.creating = !this.calendar.creating;
                            if this.calendar.creating {
                                this.calendar.fields = CalendarState::default_fields();
                                this.calendar.focus = 0;
                                this.calendar.status = None;
                            }
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(self.read_button("cal-refresh", "Refresh", Self::load_calendar, cx))
                    .when_some(self.calendar.status, |d, msg| {
                        d.child(div().text_color(rgb(colors.muted)).truncate().child(msg))
                    }),
            )
            .child(
                div()
                    .id("calendar-events")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .overflow_y_scroll()
                    .when(self.calendar.events.is_empty(), |d| {
                        d.child(
                            div()
                                .p_5()
                                .text_sm()
                                .text_color(rgb(colors.muted))
                                .child("No events in this 14-day range."),
                        )
                    })
                    .children(self.calendar.events.iter().enumerate().map(|(i, ev)| {
                        let selected = self.calendar.selected == Some(i) && !self.calendar.creating;
                        let badge = response_label(ev.response, ev.cancelled);
                        let when = if ev.all_day {
                            format!("{} · All day", ev.start.get(..10).unwrap_or(&ev.start))
                        } else {
                            format!(
                                "{} → {}",
                                ev.start.get(..16).unwrap_or(&ev.start).replace('T', " "),
                                ev.end.get(11..16).unwrap_or(&ev.end)
                            )
                        };
                        div()
                            .id(("cal-ev", i))
                            .cursor_pointer()
                            .px_4()
                            .py_3()
                            .border_b_1()
                            .border_color(rgb(colors.border))
                            .bg(rgb(if selected {
                                colors.wash
                            } else {
                                colors.surface
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.calendar.creating = false;
                                this.calendar.selected = Some(i);
                                cx.notify();
                            }))
                            .child(
                                line()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(rgb(colors.muted))
                                    .child(div().flex_1().truncate().child(when))
                                    .when(!badge.is_empty(), |d| {
                                        d.child(div().text_color(rgb(colors.blue)).child(badge))
                                    }),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(single_line(&ev.subject)),
                            )
                            .when_some(ev.location.as_ref(), |d, loc| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(colors.muted))
                                        .truncate()
                                        .child(single_line(loc)),
                                )
                            })
                    })),
            );

        let detail_pane = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .p_6()
            .gap_4()
            .bg(rgb(colors.surface));

        let detail_pane = if self.calendar.creating {
            let mut form = detail_pane.child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("New personal event (no invitations sent)"),
            );
            for (idx, label) in FIELD_LABELS.iter().enumerate() {
                let focused = self.calendar.focus == idx;
                let value = self.calendar.fields[idx].clone();
                form = form.child(
                    div()
                        .id(("cal-field", idx))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.calendar.focus = idx;
                            cx.notify();
                        }))
                        .child(div().text_xs().text_color(rgb(colors.muted)).child(*label))
                        .child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(if focused {
                                    colors.blue
                                } else {
                                    colors.border
                                }))
                                .child(if value.is_empty() && focused {
                                    "|".into()
                                } else if focused {
                                    format!("{value}|")
                                } else if value.is_empty() {
                                    " ".into()
                                } else {
                                    value
                                }),
                        ),
                );
            }
            form.child(
                line()
                    .gap_3()
                    .child(self.read_button(
                        "cal-submit",
                        "Create event",
                        Self::submit_calendar_event,
                        cx,
                    ))
                    .child(self.read_button(
                        "cal-cancel",
                        "Cancel",
                        |this, cx| {
                            this.calendar.creating = false;
                            cx.notify();
                        },
                        cx,
                    )),
            )
        } else if let Some(ev) = self
            .calendar
            .selected
            .and_then(|i| self.calendar.events.get(i))
        {
            let ev_id = ev.id.clone();
            let can_rsvp =
                ev.is_meeting && !ev.is_organizer && !ev.cancelled && self.model.pending.is_none();
            let badge = response_label(ev.response, ev.cancelled);
            detail_pane
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(single_line(&ev.subject)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(colors.muted))
                        .child(format!("{}  →  {}", ev.start, ev.end)),
                )
                .when_some(ev.location.as_ref(), |d, loc| {
                    d.child(
                        div()
                            .text_sm()
                            .child(format!("Location: {}", single_line(loc))),
                    )
                })
                .when_some(ev.organizer.as_ref(), |d, org| {
                    d.child(
                        div()
                            .text_sm()
                            .child(format!("Organizer: {}", single_line(org))),
                    )
                })
                .when(!badge.is_empty(), |d| {
                    d.child(
                        div()
                            .text_sm()
                            .text_color(rgb(colors.blue))
                            .child(format!("Status: {badge}")),
                    )
                })
                .when(can_rsvp, |d| {
                    d.child(
                        line()
                            .gap_3()
                            .children(
                                [Rsvp::Accept, Rsvp::Tentative, Rsvp::Decline]
                                    .into_iter()
                                    .map(|rsvp| {
                                        let id = ev_id.clone();
                                        div()
                                            .id(rsvp.label())
                                            .cursor_pointer()
                                            .rounded_md()
                                            .px_3()
                                            .py_1()
                                            .bg(rgb(colors.wash))
                                            .text_color(rgb(colors.blue))
                                            .text_sm()
                                            .child(rsvp.label())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.calendar.status = Some("Sending response…");
                                                this.request(
                                                    Action::Calendar(Arc::new(
                                                        CalendarCommand::Respond {
                                                            event: id.clone(),
                                                            rsvp,
                                                            notify: this.config.is_none(),
                                                        },
                                                    )),
                                                    cx,
                                                );
                                            }))
                                    }),
                            )
                            .child(div().text_xs().text_color(rgb(colors.muted)).child(
                                if self.config.is_some() {
                                    "Demo · no notification"
                                } else {
                                    "Responding notifies the organizer"
                                },
                            )),
                    )
                })
                .when(!ev.preview.trim().is_empty(), |d| {
                    d.child(
                        div()
                            .pt_2()
                            .border_t_1()
                            .border_color(rgb(colors.border))
                            .text_sm()
                            .child(ev.preview.clone()),
                    )
                })
        } else {
            detail_pane.child(
                div()
                    .text_sm()
                    .text_color(rgb(colors.muted))
                    .child("Select an event or click + New event."),
            )
        };

        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(list_pane)
            .child(detail_pane)
    }
}
