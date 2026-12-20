//! Recognize visible text only. Parsing a URL never resolves it.
use super::*;
use gpui::{HighlightStyle, InteractiveText, StyledText};
use std::ops::Range;
use url::Url;

fn links(text: &str) -> Vec<(Range<usize>, Url)> {
    let mut result = Vec::new();
    let mut end = 0;
    for (start, _) in text.match_indices("https://") {
        if start < end
            || !text[..start]
                .chars()
                .next_back()
                .is_none_or(|c| c.is_whitespace() || "([<\"'".contains(c))
        {
            continue;
        }
        let raw = text[start..]
            .split(|c: char| c.is_whitespace() || "<>\"".contains(c))
            .next()
            .unwrap_or_default();
        end = start + raw.len();
        let value = raw.trim_end_matches(['.', ',', ')', ']', '\'']);
        let authority = value[8..].split(['/', '?', '#']).next().unwrap_or_default();
        if value.len() > 2048
            || authority.is_empty()
            || authority.contains(['@', '%'])
            || value.contains('\\')
            || !value.bytes().all(|b| b.is_ascii_graphic())
        {
            continue;
        }
        let Ok(url) = Url::parse(value) else {
            continue;
        };
        if url.domain().is_some_and(|d| d.contains('.')) && url.port().is_none() {
            result.push((start..start + value.len(), url));
            if result.len() == 32 {
                break;
            }
        }
    }
    result
}

impl Reader {
    pub(super) fn paragraph(&self, text: &str, index: usize, cx: &mut Context<Self>) -> Div {
        let row = div().w_full().mb_4().when(rtl(text), |d| d.text_right());
        if self.config.is_some() || !text.contains("https://") {
            return row.child(text.to_owned());
        }
        let links = links(text);
        if links.is_empty() {
            return row.child(text.to_owned());
        }
        let (ranges, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
        let styled =
            StyledText::new(text.to_owned()).with_highlights(ranges.iter().cloned().map(|r| {
                (
                    r,
                    HighlightStyle {
                        color: Some(rgb(self.colors.blue).into()),
                        ..Default::default()
                    },
                )
            }));
        let reader = cx.weak_entity();
        row.child(InteractiveText::new(("link", index), styled).on_click(
            ranges,
            move |i, _, cx| {
                let _ = reader.update(cx, |this, cx| {
                    this.review_link = Some(urls[i].clone());
                    cx.notify();
                });
            },
        ))
    }

    pub(super) fn link_prompt(&self, url: &Url, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .px_6()
            .py_5()
            .gap_4()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Open this link in your browser?"),
            )
            .child(div().child(url.domain().unwrap_or_default().to_owned()))
            .child(self.detail("The site may learn you opened this message.".into()))
            .child(
                div()
                    .id("full-url")
                    .max_h(px(135.))
                    .overflow_y_scroll()
                    .text_sm()
                    .child(url.as_str().to_owned()),
            )
            .child(
                line()
                    .gap_4()
                    .child(self.read_button(
                        "cancel-link",
                        "Cancel",
                        |this, cx| {
                            this.review_link = None;
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(self.read_button(
                        "visit-link",
                        "Open in browser",
                        |this, cx| {
                            if let Some(url) = this.review_link.take()
                                && this.config.is_none()
                            {
                                cx.open_url(url.as_str());
                            }
                            cx.notify();
                        },
                        cx,
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recognize_visible_https_destinations_with_utf8_offsets() {
        let text = "مرحبا <https://example.invalid/a?u=1> or (https://two.invalid).";
        let found = links(text);
        assert_eq!(found.len(), 2);
        assert_eq!(&text[found[0].0.clone()], "https://example.invalid/a?u=1");
        assert_eq!(found[1].1.as_str(), "https://two.invalid/");
    }
    #[test]
    fn no_embedded_credentials_local_targets_or_hidden_directions() {
        for text in [
            "http://example.invalid",
            "file:///tmp/image",
            "javascript:alert(0)",
            "https://127.0.0.1/x",
            "https://localhost/",
            "https://host.invalid:8443/",
            "https://good.invalid@bad.invalid",
            "https://good.invalid\\@bad.invalid",
            "https:///other.invalid",
            "https://x.invalid/\u{202e}evil",
            "abc=https://example.invalid",
        ] {
            assert!(links(text).is_empty());
        }
    }
}
