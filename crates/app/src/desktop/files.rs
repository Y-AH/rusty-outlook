//! File selection is a native gesture tied to this session and message.
use super::*;
use outlook_core::Attachment;
use outlook_web::{Transfer, safe_name};

impl Reader {
    pub(super) fn attachment(
        &self,
        item: &Item,
        file: &Attachment,
        index: (usize, usize),
        cx: &mut Context<Self>,
    ) -> Div {
        let size = file
            .size
            .map(|n| format!(" · {} KB", n.div_ceil(1024)))
            .unwrap_or_default();
        let name = safe_name(&file.name);
        let kind = std::path::Path::new(&name)
            .extension()
            .and_then(|value| value.to_str())
            .filter(|value| value.len() <= 8)
            .unwrap_or("File")
            .to_uppercase();
        let row = line()
            .gap_2()
            .text_sm()
            .p_2()
            .rounded_md()
            .bg(rgb(self.colors.sidebar))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(self.colors.wash))
                    .child(kind),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(format!("{name}{size}")),
            );
        let Some(id) = file.id.clone() else {
            return row;
        };
        if self.config.is_some()
            || self.model.mode.startup_page
            || self.model.mode.access.lists != Access::Verified
        {
            return row;
        }
        if let Some(Action::Transfer(task)) = &self.model.pending
            && matches!(&**task,Transfer::Download(_,key,file_id,_) if key==&item.id && file_id==&id)
        {
            return row.child("Downloading…").child(self.read_button(
                "stop-download",
                "Cancel",
                Self::cancel_file,
                cx,
            ));
        }
        if self.writing() || self.choosing_destination {
            return row;
        }
        let key = item.id.clone();
        row.child(
            div()
                .id(format!("download-{}-{}", index.0, index.1))
                .cursor_pointer()
                .text_color(rgb(self.colors.blue))
                .child("Save as…")
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.choosing_destination || this.writing() {
                        return;
                    }
                    let Some(conv) = this.selected_id() else {
                        return;
                    };
                    let generation = this.model.generation;
                    let key = key.clone();
                    let id = id.clone();
                    let Some(home) = std::env::var_os("HOME") else {
                        return;
                    };
                    let picker = cx.prompt_for_new_path(std::path::Path::new(&home), Some(&name));
                    this.choosing_destination = true;
                    cx.notify();
                    cx.spawn(async move |this, cx| {
                        let result = picker.await;
                        let _ = this.update(cx, |this, cx| {
                            if generation != this.model.generation {
                                return;
                            }
                            this.choosing_destination = false;
                            if this.selected_id().as_ref() != Some(&conv) || this.writing() {
                                cx.notify();
                                return;
                            }
                            match result {
                                Ok(Ok(Some(path))) => this.request(
                                    Action::Transfer(Arc::new(Transfer::Download(
                                        conv, key, id, path,
                                    ))),
                                    cx,
                                ),
                                Ok(Ok(None)) => (),
                                _ => this.model.status = "Couldn’t choose a destination.",
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                })),
        )
    }

    pub(super) fn cancel_file(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            worker.cancel_file();
        }
        cx.notify();
    }
}
