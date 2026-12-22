//! Plain text for the two authorized message body fields. No browser DOM,
//! resource loader, URL resolver, CSS evaluator or HTML output.
use ego_tree::iter::Edge;
use scraper::{ElementRef, Html, Node, Selector, node::Element};

const MAX_BYTES: usize = 256 * 1024;
const MAX_TAGS: usize = 4096;

#[derive(Debug, PartialEq, Eq)]
pub enum RichBlock {
    Heading(String),
    Paragraph(String),
    Table(Vec<Vec<String>>),
    Link { text: String, href: String },
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RichDocument {
    pub blocks: Vec<RichBlock>,
    pub signature: Vec<RichBlock>,
    pub quoted: Vec<RichBlock>,
    pub inline_images: usize,
    pub blocked_images: usize,
}

/// Parse an inert document. Only the reader decides whether a link can be
/// reviewed; this parser never resolves or fetches its destination.
pub fn rich_document(source: &str) -> Option<RichDocument> {
    if source.len() > MAX_BYTES || source.matches('<').count() > MAX_TAGS {
        return None;
    }
    let html = Html::parse_document(source);
    let mut result = RichDocument::default();
    let table_rows = Selector::parse("tr").expect("static selector");
    let mut covered = None;
    enum Section {
        Quote,
        Signature,
    }
    for edge in html.tree.root().traverse() {
        let node = match edge {
            Edge::Close(node) => {
                if covered == Some(node.id()) {
                    covered = None;
                }
                continue;
            }
            Edge::Open(node) => node,
        };
        if covered.is_some() {
            continue;
        }
        let section = node.ancestors().filter_map(ElementRef::wrap).find_map(|e| {
            if e.value().name() == "blockquote" {
                Some(Section::Quote)
            } else if e
                .value()
                .classes()
                .any(|c| c.eq_ignore_ascii_case("signature"))
            {
                Some(Section::Signature)
            } else {
                None
            }
        });
        let blocks = match section {
            Some(Section::Quote) => &mut result.quoted,
            Some(Section::Signature) => &mut result.signature,
            None => &mut result.blocks,
        };
        if let Some(element) = ElementRef::wrap(node) {
            let tag = element.value();
            if skip(tag) {
                covered = Some(node.id());
            } else if tag.name() == "table" {
                let rows: Vec<Vec<String>> = element
                    .select(&table_rows)
                    .take(64)
                    .filter(|row| {
                        !row.ancestors()
                            .take_while(|n| n.id() != node.id())
                            .filter_map(ElementRef::wrap)
                            .any(|e| skip(e.value()))
                    })
                    .map(|row| {
                        row.child_elements()
                            .filter(|cell| {
                                matches!(cell.value().name(), "td" | "th") && !skip(cell.value())
                            })
                            .take(12)
                            .map(|cell| plain(&cell.html()).unwrap_or_default())
                            .collect()
                    })
                    .collect();
                if rows.iter().any(|row| row.len() > 1) {
                    blocks.push(RichBlock::Table(rows));
                    covered = Some(node.id());
                }
            } else if matches!(
                tag.name(),
                "a" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "pre"
            ) {
                if let Some(text) = plain(&element.html()) {
                    blocks.push(match tag.name() {
                        "a" if tag.attr("href").is_some() => RichBlock::Link {
                            text,
                            href: tag.attr("href").unwrap_or_default().to_owned(),
                        },
                        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => RichBlock::Heading(text),
                        _ => RichBlock::Paragraph(text),
                    });
                }
                covered = Some(node.id());
            } else if tag.name() == "img" {
                if tag.attr("src").is_some_and(|s| s.starts_with("cid:")) {
                    result.inline_images += 1;
                } else if tag.attr("src").is_some() {
                    result.blocked_images += 1;
                }
            }
        } else if let Node::Text(text) = node.value() {
            let text = text.trim();
            if !text.is_empty() {
                blocks.push(RichBlock::Paragraph(text.to_owned()));
            }
        }
    }
    Some(result)
}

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
    fn rich_document_keeps_data_tables_and_separates_hidden_or_collapsible_content() {
        let doc = rich_document(
            "<div hidden>preheader <img src='https://example.invalid'></div>\
            <h2>Rooms</h2><table><tr><th>Team</th><th>Room</th></tr>\
            <tr><td>التصميم</td><td>Atlas</td></tr></table><script>ignore me</script>\
            <p><a href='https://rooms.example.invalid'>Room map</a></p>\
            <div class='signature'>Facilities</div><blockquote>Older plan</blockquote>\
            <img src='cid:diagram'><img src='https://tracking.example.invalid/pixel'>",
        )
        .unwrap();
        assert_eq!(
            doc.signature,
            vec![RichBlock::Paragraph("Facilities".into())]
        );
        assert_eq!(doc.quoted, vec![RichBlock::Paragraph("Older plan".into())]);
        assert_eq!((doc.inline_images, doc.blocked_images), (1, 1));
        assert_eq!(
            doc.blocks,
            vec![
                RichBlock::Heading("Rooms".into()),
                RichBlock::Table(vec![
                    vec!["Team".into(), "Room".into()],
                    vec!["التصميم".into(), "Atlas".into()]
                ]),
                RichBlock::Link {
                    text: "Room map".into(),
                    href: "https://rooms.example.invalid".into()
                },
            ]
        );
        assert!(rich_document(&"<p>".repeat(MAX_TAGS + 1)).is_none());
    }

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
