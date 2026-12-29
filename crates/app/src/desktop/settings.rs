//! Account settings own the listener. Keyring operations run off the UI thread.
use super::*;
use crate::mcp::{
    ENDPOINT, Listener,
    auth::{self, Action as Change, Identity},
};
use gpui::ClipboardItem;

#[derive(Default)]
pub(super) struct Mcp {
    listener: Option<Listener>,
    status_task: Option<gpui::Task<()>>,
    cancelled: Arc<AtomicBool>,
    pending: bool,
    enabled: bool,
    notice: &'static str,
}

impl Drop for Mcp {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl Reader {
    pub(super) fn toggle_account_menu(&mut self, cx: &mut Context<Self>) {
        self.confirm_sign_out = false;
        self.account_menu = !self.account_menu;
        // Keep at most one refresh timer, even on rapid close and reopen.
        self.mcp.status_task = self.account_menu.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let open = this.update(cx, |reader, cx| {
                        if reader.account_menu && reader.mcp.listener.is_some() {
                            cx.notify();
                        }
                        reader.account_menu
                    });
                    if !open.unwrap_or(false) {
                        break;
                    }
                }
            })
        });
        cx.notify();
    }

    pub(super) fn change_mcp(&mut self, action: Change, cx: &mut Context<Self>) {
        let Some(mail) = self.model.mail.as_ref() else {
            return;
        };
        if self.mcp.pending || self.signing_out {
            return;
        }
        if action == Change::Disable
            && let Some(listener) = &self.mcp.listener
        {
            listener.events.revoke();
        }
        self.mcp.listener = None;
        // Reserve the port before saving a new opt-in. On automatic restore
        // wait for the saved identity check before opening any socket.
        let reserved = if matches!(action, Change::Enable | Change::Rotate) {
            match Listener::bind() {
                Ok(socket) => Some(socket),
                Err(error) => {
                    self.mcp.notice = error;
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        self.mcp.pending = true;
        self.mcp.notice = "";
        let generation = self.model.generation;
        let identity = self
            .config
            .is_none()
            .then(|| Identity::verified(mail, &self.model.address));
        let cancelled = self.mcp.cancelled.clone();
        let operation = cx.background_spawn(async move {
            match identity {
                Some(identity) => auth::change(Some(identity), action, &cancelled),
                None if action == Change::Disable => Ok(None),
                None => auth::generate().map(|token| {
                    Some(auth::Access {
                        token,
                        events: crate::mcp::events::Events::new(),
                    })
                }),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = operation.await;
            let _ = this.update(cx, |reader, cx| {
                if reader.model.generation != generation || reader.model.mail.is_none() {
                    return;
                }
                let state = &mut reader.mcp;
                state.pending = false;
                match result {
                    Ok(Some(access)) => {
                        state.enabled = true;
                        let Some(worker) = &reader.worker else { return };
                        let socket = reserved.map_or_else(Listener::bind, Ok);
                        match socket.and_then(|s| Listener::launch(worker.hub.clone(), s, access)) {
                            Ok(listener) => state.listener = Some(listener),
                            Err(error) => state.notice = error,
                        }
                    }
                    Ok(None) => state.enabled = false,
                    Err(_) if action == Change::Disable => {
                        state.notice =
                            "Stopped. Could not save this change. Retry before restarting.";
                    }
                    Err(error) => {
                        // A grant with an unreadable journal still needs a
                        // working Disable control to clear it.
                        if error == auth::STORAGE {
                            state.enabled = true;
                        }
                        state.notice = error;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn mcp_settings(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.mcp;
        let live = state.listener.as_ref().filter(|s| s.running());
        let info = if state.pending {
            "Updating…".to_owned()
        } else if live.is_some_and(|s| s.events.storage_failed()) {
            "Events paused · Check local storage".to_owned()
        } else if let Some(server) = live {
            format!(
                "Running · Connections {} · Watches {}",
                server.events.connections(),
                server.events.subscribers()
            )
        } else if state.enabled {
            "Stopped".to_owned()
        } else {
            "Off".to_owned()
        };
        let button = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .rounded_md()
                .px_2()
                .py_1()
                .text_color(rgb(self.colors.blue))
                .child(text)
                .hover(|s| s.bg(rgb(self.colors.wash)))
        };
        let toggle = button(
            "mcp-enable",
            if state.enabled {
                "Disable MCP"
            } else {
                "Enable MCP"
            },
        )
        .bg(rgb(self.colors.wash))
        .on_click(cx.listener(|this, _, _, cx| {
            let action = if this.mcp.enabled {
                Change::Disable
            } else {
                Change::Enable
            };
            this.change_mcp(action, cx);
        }));
        let heading = line()
            .gap_3()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("MCP server"))
            .child(
                div()
                    .flex_1()
                    .text_color(rgb(if live.is_some() {
                        self.colors.accent
                    } else {
                        self.colors.muted
                    }))
                    .child(info),
            )
            .when(!state.pending, |d| d.child(toggle));
        let mut panel = div().flex().flex_col().gap_1().px_5().py_2().text_sm()
            .border_t_1().border_color(rgb(self.colors.border)).bg(rgb(self.colors.sidebar))
            .child(heading)
            .child(div().text_color(rgb(self.colors.muted)).child(
                "Local clients can read mail, save attachments to Downloads and share content with their model."));
        if live.is_some() {
            let copy_url =
                button("mcp-copy-url", "Copy URL").on_click(cx.listener(|this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(ENDPOINT.into()));
                    this.mcp.notice = "URL copied";
                    cx.notify();
                }));
            let copy_config = button("mcp-config", "Copy OpenCode config").on_click(cx.listener(
                |this, _, _, cx| {
                    let config = serde_json::json!({"mcp":{"servers":{"rusty-outlook":{
                        "type":"remote", "url":ENDPOINT, "oauth":false, "protocol":"2026-07-28",
                        "headers":{"Authorization":"Bearer {env:RUSTY_OUTLOOK_MCP_TOKEN}"}
                    }}}});
                    cx.write_to_clipboard(ClipboardItem::new_string(config.to_string()));
                    this.mcp.notice = "Config copied. Supply RUSTY_OUTLOOK_MCP_TOKEN separately.";
                    cx.notify();
                },
            ));
            let copy_token =
                button("mcp-token", "Copy token").on_click(cx.listener(|this, _, _, cx| {
                    if let Some(listener) = &this.mcp.listener {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            listener.token.to_string(),
                        ));
                        this.mcp.notice =
                            "Token copied. Keep it private and clear the clipboard after use.";
                        cx.notify();
                    }
                }));
            let rotate = button("mcp-rotate", "Regenerate token")
                .on_click(cx.listener(|this, _, _, cx| this.change_mcp(Change::Rotate, cx)));
            panel = panel
                .child(
                    line()
                        .gap_2()
                        .child(ENDPOINT)
                        .child(copy_url)
                        .child(copy_config),
                )
                .child(line().gap_2().child(copy_token).child(rotate));
        }
        panel.when(!state.notice.is_empty(), |d| {
            d.child(div().child(state.notice))
        })
    }
}
