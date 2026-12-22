//! Recognize visible text only. Parsing a URL never resolves it.
use super::*;
use gpui::{HighlightStyle, InteractiveText, StyledText};
use std::ops::Range;
use url::Url;

pub(super) fn https_destination(value: &str) -> Option<Url> {
    let authority = value
        .strip_prefix("https://")?
        .split(['/', '?', '#'])
        .next()?;
    if value.len() > 2048
        || authority.is_empty()
        || authority.contains(['@', '%'])
        || value.contains('\\')
        || !value.bytes().all(|b| b.is_ascii_graphic())
    {
        return None;
    }
    let url = Url::parse(value).ok()?;
    (url.domain().is_some_and(|d| d.contains('.')) && url.port().is_none()).then_some(url)
}

fn review_destination(url: &Url) -> Url {
    if url
        .domain()
        .is_some_and(|host| host.ends_with(".safelinks.protection.outlook.com"))
        && let Some(target) = url
            .query_pairs()
            .find_map(|(k, v)| (k == "url").then_some(v))
        && let Some(destination) = https_destination(&target)
    {
        return destination;
    }
    url.clone()
}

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
        let Some(url) = https_destination(value) else {
            continue;
        };
        result.push((start..start + value.len(), url));
        if result.len() == 32 {
            break;
        }
    }
    result
}

impl Reader {
    pub(super) fn paragraph(&self, text: &str, index: usize, cx: &mut Context<Self>) -> Div {
        let row = div().w_full().mb_4().when(rtl(text), |d| d.text_right());
        if self
            .config
            .is_some_and(|c| c.scenario != Scenario::Showcase)
            || !text.contains("https://")
        {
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
                    this.review_link = Some(review_destination(&urls[i]));
                    cx.notify();
                });
            },
        ))
    }

    pub(super) fn document_link(
        &self,
        text: String,
        href: &str,
        id: (usize, &'static str, usize),
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(destination) = https_destination(href).map(|url| review_destination(&url)) else {
            return div().child(text);
        };
        div().child(
            div()
                .id(format!("document-link-{}-{}-{}", id.0, id.1, id.2))
                .cursor_pointer()
                .text_color(rgb(self.colors.blue))
                .child(text)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.review_link = Some(destination.clone());
                    cx.notify();
                })),
        )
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
                    .child(if self.config.is_some() {
                        "Review link destination"
                    } else {
                        "Open this link in your browser?"
                    }),
            )
            .child(div().child(url.domain().unwrap_or_default().to_owned()))
            .child(self.detail(if self.config.is_some() {
                "Demo links stay inside Rusty Outlook.".into()
            } else {
                "The site may learn you opened this message.".into()
            }))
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
                    .when(self.config.is_none(), |d| {
                        d.child(self.read_button(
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
                        ))
                    }),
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

    #[test]
    fn review_unwraps_only_microsoft_safe_links_with_https_destinations() {
        let wrapped = Url::parse("https://nam01.safelinks.protection.outlook.com/?url=https%3A%2F%2Frooms.example.invalid%2F").unwrap();
        assert_eq!(
            review_destination(&wrapped).as_str(),
            "https://rooms.example.invalid/"
        );
        for url in [
            "https://safelinks.protection.outlook.com.example.invalid/?url=https%3A%2F%2Frooms.example.invalid",
            "https://nam01.safelinks.protection.outlook.com/?url=http%3A%2F%2Frooms.example.invalid",
            "https://nam01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fname%40rooms.example.invalid",
        ] {
            let unchanged = Url::parse(url).unwrap();
            assert_eq!(review_destination(&unchanged), unchanged);
        }
    }
}
