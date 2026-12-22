use gpui::{Svg, prelude::*, px, rgb, svg};

pub(super) enum Icon {
    Inbox,
    Sent,
    Archive,
    Deleted,
    Folder,
    Clip,
    Search,
    Mail,
    Shield,
    Minimize,
    Close,
}

impl Icon {
    pub(super) fn draw(self, color: u32) -> Svg {
        let path = match self {
            Self::Inbox => "M3 13 6 5h12l3 8v6H3z M3 13h5l2 3h4l2-3h5",
            Self::Sent => "M3 4 22 12 3 20l2-8z M5 12h17",
            Self::Archive => "M3 4h18v4H3z M5 8v12h14V8 M10 12h4",
            Self::Deleted => "M4 6h16 M9 6V3h6v3 M6 6l1 15h10l1-15 M10 10v7 M14 10v7",
            Self::Folder => "M3 5h7l2 2h9v12H3z",
            Self::Clip => "M8 12l6-6a3 3 0 0 1 4 4L9 19a4 4 0 0 1-6-6l9-9a6 6 0 0 1 8 8l-8 8",
            Self::Search => "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0M15 15l6 6",
            Self::Mail => "M3 5h18v14H3z M3 6l9 7 9-7",
            Self::Shield => "M12 3 4 6v6q0 5 8 9 8-4 8-9V6z M8 12l3 3 5-6",
            Self::Minimize => "M6 17h12",
            Self::Close => "M6 6l12 12 M6 18 18 6",
        };
        let data = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{path}" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
        );
        svg()
            .data(data.as_bytes())
            .size(px(18.))
            .text_color(rgb(color))
    }
}
