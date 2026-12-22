use super::*;

impl Reader {
    pub(super) fn read_button(
        &self,
        id: &'static str,
        label: &'static str,
        open: fn(&mut Self, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        div()
            .id(id)
            .cursor_pointer()
            .rounded_md()
            .px_3()
            .py_2()
            .bg(rgb(self.colors.blue))
            .text_color(rgb(self.colors.surface))
            .text_sm()
            .child(label)
            .hover(|s| s.opacity(0.85))
            .on_click(cx.listener(move |this, _, _, cx| open(this, cx)))
    }
}

pub(super) fn avatar(sender: &str) -> Div {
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
        .child(theme::initials(sender))
}
