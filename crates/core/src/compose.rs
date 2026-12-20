//! Session-local draft preparation. No persistence, upload or delivery.
use crate::{Item, ItemId, MessageDetails, ReadingText};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response {
    Reply,
    ReplyAll,
    Forward,
}

#[derive(Default)]
pub struct Draft {
    pub reference: Option<(Response, ItemId)>,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
}

/// Only use explicit mailbox addresses. A display name, even one that
/// looks like an email address, never becomes a recipient by itself.
pub fn suggestion(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && address.len() <= 254
        && !domain.contains('@')
        && address
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b"<>,;:\\\"()".contains(&b))
}

fn recipients(details: &MessageDetails, kind: Response, own: &str) -> (String, String) {
    if kind == Response::Forward {
        return Default::default();
    }
    let mut seen = HashSet::from([own.to_ascii_lowercase()]);
    let mut take = |value: &&str| suggestion(value) && seen.insert(value.to_ascii_lowercase());
    fn addresses(list: &[crate::Recipient]) -> impl Iterator<Item = &str> {
        list.iter().filter_map(|p| p.address.as_deref())
    }
    let mut to = Vec::new();
    if let Some(reply_to) = &details.reply_to {
        to.extend(addresses(reply_to).filter(&mut take));
    } else if let Some(from) = details.from.as_deref().filter(&mut take) {
        to.push(from);
    }
    let mut cc = Vec::new();
    if kind == Response::ReplyAll {
        to.extend(addresses(details.to.as_deref().unwrap_or_default()).filter(&mut take));
        cc.extend(addresses(details.cc.as_deref().unwrap_or_default()).filter(take));
    }
    (to.join("; "), cc.join("; "))
}

impl Draft {
    pub fn respond(kind: Response, item: &Item, subject: &str, own: &str) -> Option<Self> {
        let text = match item.reading_text() {
            ReadingText::Unique(s) | ReadingText::Normalized(s) => {
                item.alternate_text().unwrap_or(s)
            }
            ReadingText::Preview(_) | ReadingText::Unavailable => return None,
        };
        let (to, cc) = recipients(&item.details, kind, own);
        let prefix = match kind {
            Response::Reply | Response::ReplyAll => "Re:",
            Response::Forward => "Fw:",
        };
        let mut subject = single_line(subject);
        if !subject
            .get(..prefix.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        {
            subject = format!("{prefix} {subject}");
        }
        let sender = item
            .details
            .from
            .as_deref()
            .or(item.sender.as_deref())
            .unwrap_or("Unknown sender");
        let mut body = format!("\n\n{} wrote\n", single_line(sender));
        for line in text.lines() {
            body.push_str("> ");
            body.push_str(line);
            body.push('\n');
        }
        Some(Self {
            reference: Some((kind, item.id.clone())),
            to,
            cc,
            subject,
            body,
            ..Default::default()
        })
    }
}

fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Recipient;
    fn people(list: &[&str]) -> Option<Vec<Recipient>> {
        Some(
            list.iter()
                .map(|s| Recipient {
                    name: None,
                    address: Some(s.to_string()),
                })
                .collect(),
        )
    }

    #[test]
    fn replies_respect_reply_to_and_deduplicate_addresses_across_fields() {
        let details = MessageDetails {
            from: Some("sales@example.invalid".into()),
            reply_to: people(&["support@example.invalid"]),
            to: people(&["me@example.invalid", "other@example.invalid"]),
            cc: people(&[
                "OTHER@example.invalid",
                "support@example.invalid",
                "extra@example.invalid",
            ]),
            ..Default::default()
        };
        assert_eq!(
            recipients(&details, Response::Reply, "ME@example.invalid"),
            ("support@example.invalid".into(), String::new())
        );
        assert_eq!(
            recipients(&details, Response::ReplyAll, "ME@example.invalid"),
            (
                "support@example.invalid; other@example.invalid".into(),
                "extra@example.invalid".into()
            )
        );
        assert_eq!(
            recipients(&details, Response::Forward, "ME@example.invalid"),
            Default::default()
        );
    }

    #[test]
    fn invalid_or_name_only_addresses_are_never_suggested() {
        for value in [
            "@test",
            "a@",
            "a@b@c",
            "a@b;other@c",
            "x@b\r\nBcc: y@c",
            "a@b,other@b",
            "a\u{202e}@b",
        ] {
            assert!(!suggestion(value));
        }
        let details = MessageDetails {
            from: Some("someone@example.invalid".into()),
            reply_to: Some(vec![Recipient {
                name: Some("fake@example.invalid".into()),
                address: None,
            }]),
            ..Default::default()
        };
        assert_eq!(
            recipients(&details, Response::Reply, ""),
            Default::default()
        );
    }
}
