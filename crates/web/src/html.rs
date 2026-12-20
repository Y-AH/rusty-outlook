//! Plain text for the two authorized message body fields. No browser DOM,
//! resource loader, URL resolver, CSS evaluator or HTML output.
use ego_tree::iter::Edge;
use scraper::{Html, Node, node::Element};

const MAX_BYTES: usize = 256 * 1024;
const MAX_TAGS: usize = 4096;

fn skip(element: &Element) -> bool {
    matches!(
        element.name(),
        "head"
            | "title"
            | "script"
            | "style"
            | "template"
            | "noscript"
            | "iframe"
            | "object"
            | "embed"
            | "svg"
            | "math"
            | "audio"
            | "video"
            | "canvas"
            | "select"
            | "textarea"
            | "button"
            | "noembed"
            | "xmp"
            | "plaintext"
    ) || element.attr("hidden").is_some()
        || element
            .attr("aria-hidden")
            .is_some_and(|s| s.eq_ignore_ascii_case("true"))
        || element.attr("style").is_some_and(|style| {
            // Common inline preheaders. Do not interpret stylesheets.
            style.split(';').any(|entry| {
                let Some((name, value)) = entry.split_once(':') else {
                    return false;
                };
                let value = value.split('!').next().unwrap_or_default().trim();
                [
                    ("display", "none"),
                    ("visibility", "hidden"),
                    ("mso-hide", "all"),
                ]
                .iter()
                .any(|(k, v)| name.trim().eq_ignore_ascii_case(k) && value.eq_ignore_ascii_case(v))
            })
        })
}

#[derive(Default)]
struct Text {
    value: String,
    space: bool,
    breaks: u8,
}

impl Text {
    fn push(&mut self, text: &str, pre: bool) {
        for c in text.chars() {
            if !pre && (c.is_ascii_whitespace() || c == '\u{a0}') {
                self.space = true;
                continue;
            }
            if !self.value.is_empty() {
                match self.breaks {
                    2 => self.value.push_str("\n\n"),
                    1 => self.value.push('\n'),
                    _ if self.space => self.value.push(' '),
                    _ => {}
                }
            }
            self.breaks = 0;
            self.space = false;
            self.value.push(c);
        }
    }
}

pub(super) fn plain(source: &str) -> Option<String> {
    if source.len() > MAX_BYTES || source.matches('<').count() > MAX_TAGS {
        return None;
    }
    let document = Html::parse_document(source);
    let mut text = Text::default();
    let mut ignored = None;
    let mut pre = 0usize;
    let mut lists: Vec<Option<usize>> = Vec::new();
    let mut cells: Vec<usize> = Vec::new();
    for edge in document.tree.root().traverse() {
        let (node, opening) = match edge {
            Edge::Open(node) => (node, true),
            Edge::Close(node) => (node, false),
        };
        if let Some(id) = ignored {
            if !opening && id == node.id() {
                ignored = None;
            }
            continue;
        }
        match node.value() {
            Node::Text(value) if opening => text.push(value, pre > 0),
            Node::Element(element) if opening && skip(element) => ignored = Some(node.id()),
            Node::Element(element) => match element.name() {
                "br" if opening => text.breaks = (text.breaks + 1).min(2),
                "tr" => {
                    text.breaks = text.breaks.max(1);
                    if opening {
                        cells.push(0);
                    } else {
                        cells.pop();
                    }
                }
                "td" | "th" if opening => {
                    if let Some(count) = cells.last_mut() {
                        if *count > 0 {
                            text.space = true;
                            text.push("│ ", false);
                        }
                        *count += 1;
                    }
                }
                "ol" | "ul" => {
                    if opening {
                        lists.push((element.name() == "ol").then_some(0));
                    } else {
                        lists.pop();
                    }
                }
                "li" if opening => {
                    text.breaks = text.breaks.max(1);
                    if let Some(Some(index)) = lists.last_mut() {
                        *index += 1;
                        text.push(&format!("{index}. "), false);
                    } else {
                        text.push("• ", false);
                    }
                }
                "p" | "blockquote" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => text.breaks = 2,
                "div" | "section" | "article" | "li" | "hr" | "table" | "address" => {
                    text.breaks = text.breaks.max(1);
                }
                "pre" => {
                    text.breaks = text.breaks.max(1);
                    if opening { pre += 1 } else { pre -= 1 }
                }
                _ => {}
            },
            _ => {}
        }
    }
    (!text.value.trim().is_empty() && text.value.len() <= MAX_BYTES).then_some(text.value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_multilingual_text_paragraphs_and_table_boundaries() {
        let html = "<p> أهلاً&nbsp;<b>بكم</b> &amp; welcome.</p><div>First<br>Second</div>\
                    <table><tr><td>Room</td><td>12</td></tr></table><pre>  A\n  B</pre>";
        assert_eq!(
            plain(html).unwrap(),
            "أهلاً بكم & welcome.\n\nFirst\nSecond\nRoom │ 12\n  A\n  B"
        );
    }

    #[test]
    fn list_items_are_distinct_from_surrounding_paragraphs() {
        let html = "<p>Steps</p><ol><li>One</li><li>Two</li></ol><ul><li>مرحبا</li></ul>";
        assert_eq!(plain(html).unwrap(), "Steps\n\n1. One\n2. Two\n• مرحبا");
    }

    #[test]
    fn drop_resources_active_content_and_hidden_preheaders() {
        let html = r#"<head><title>skip</title><base href="https://track.invalid/"></head>
            <body><img src="pixel" alt="skip"><style>@import 'skip'</style>
            <script>fetch('skip')</script><iframe src="skip">skip</iframe>
            <svg><text>skip</text></svg><template>skip</template>
            <span hidden>skip</span><b aria-hidden="true">skip</b>
            <div style="color:red; DISPLAY: none !important">skip</div>
            <a href="https://track.invalid/link" onclick="skip()">Visible label</a>
            &lt;inert&gt;<!-- skip --></body>"#;
        assert_eq!(plain(html).as_deref(), Some("Visible label <inert>"));
        assert!(plain("<script>skip()</script><img src='pixel'><p>&nbsp;</p>").is_none());
    }

    #[test]
    fn malformed_or_excessive_markup_cannot_expose_scripts_or_partial_results() {
        assert_eq!(
            plain("<p>Before<script>never show").as_deref(),
            Some("Before")
        );
        assert!(plain(&"x".repeat(MAX_BYTES + 1)).is_none());
        assert!(plain(&"<div>".repeat(MAX_TAGS + 1)).is_none());
    }
}
