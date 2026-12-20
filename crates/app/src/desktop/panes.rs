use super::*;

#[derive(Clone, Copy)]
pub(super) enum Divider {
    Folders,
    List,
}

#[derive(Default)]
pub(super) struct Panes {
    pub(super) dragging: Option<Divider>,
    width: f32,
    folders: Option<f32>,
    list: Option<f32>,
}

impl Panes {
    pub(super) fn layout(&mut self, width: f32) {
        self.width = width;
    }
    pub(super) fn folders(&self) -> f32 {
        self.folders
            .unwrap_or((self.width * 0.15).clamp(198., 280.))
            .clamp(164., 340.)
    }
    pub(super) fn list(&self) -> f32 {
        let max = (self.width - self.folders() - 354.).clamp(246., 670.);
        self.list
            .unwrap_or((self.width * 0.27).clamp(322., 540.))
            .clamp(246., max)
    }
}

impl Reader {
    pub(super) fn divider(&self, which: Divider, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let hover = self.colors.blue;
        div()
            .id(match which {
                Divider::Folders => "folder-width",
                Divider::List => "list-width",
            })
            .w(px(5.))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .hover(move |d| d.bg(rgb(hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    if e.click_count == 2 {
                        match which {
                            Divider::Folders => this.panes.folders = None,
                            Divider::List => this.panes.list = None,
                        }
                    } else {
                        this.panes.dragging = Some(which);
                    }
                    cx.notify();
                }),
            )
    }

    pub(super) fn drag_pane(
        &mut self,
        e: &gpui::MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.compact || e.pressed_button != Some(MouseButton::Left) {
            self.panes.dragging = None;
            return;
        }
        let x = f32::from(e.position.x);
        match self.panes.dragging {
            Some(Divider::Folders) => self.panes.folders = Some(x),
            Some(Divider::List) => self.panes.list = Some(x - self.panes.folders() - 5.),
            None => return,
        }
        cx.notify();
    }
}
