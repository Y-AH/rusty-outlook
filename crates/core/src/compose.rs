//! Plain-text composition and validation shared by the editor and service.
use crate::{Item, ItemId, MessageDetails, ReadingText};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Response {
    Reply,
    ReplyAll,
    Forward,
}

#[derive(Clone, Default, PartialEq, Eq)]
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
    let label = |part: &str| {
        (1..=63).contains(&part.len())
            && !part.starts_with('-')
            && !part.ends_with('-')
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    address.len() <= 254
        && (1..=64).contains(&local.len())
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&b))
        && domain.contains('.')
        && domain.split('.').all(label)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    Address,
    Duplicate,
    Missing,
    Limit,
    Subject,
    Body,
}

impl Invalid {
    pub fn message(self) -> &'static str {
        match self {
            Self::Address => "Enter full email addresses separated by commas or semicolons.",
            Self::Duplicate => "Remove duplicate addresses from To, Cc and Bcc.",
            Self::Missing => "Add at least one recipient to send.",
            Self::Limit => "Use at most 100 recipients.",
            Self::Subject => "Use a single subject line of up to 255 characters.",
            Self::Body => "Use plain text up to 256 KB.",
        }
    }
}

impl Draft {
    /// Never drop, infer or silently merge addresses across visibility levels.
    pub fn validate(&self, sending: bool) -> Result<[Vec<&str>; 3], Invalid> {
        let mut seen = HashSet::new();
        let mut fields = [vec![], vec![], vec![]];
        for (field, input) in fields.iter_mut().zip([&self.to, &self.cc, &self.bcc]) {
            if input.chars().any(char::is_control) {
                return Err(Invalid::Address);
            }
            let mut parts = input.split([';', ',']).peekable();
            while let Some(part) = parts.next() {
                let address = part.trim();
                if address.is_empty() && parts.peek().is_none() {
                    break;
                }
                if !suggestion(address) {
                    return Err(Invalid::Address);
                }
                if !seen.insert(address.to_ascii_lowercase()) {
                    return Err(Invalid::Duplicate);
                }
                if seen.len() > 100 {
                    return Err(Invalid::Limit);
                }
                field.push(address);
            }
        }
        if sending && seen.is_empty() {
            return Err(Invalid::Missing);
        }
        if self.subject.chars().any(char::is_control) || self.subject.chars().count() > 255 {
            return Err(Invalid::Subject);
        }
        if self.body.len() > 262144 || self.body.contains('\0') {
            return Err(Invalid::Body);
        }
        Ok(fields)
    }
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
    #[test]
    fn delivery_requires_complete_unambiguous_smtp_addresses() {
        let mut draft = Draft::default();
        assert!(draft.validate(false).is_ok());
        assert_eq!(draft.validate(true), Err(Invalid::Missing));
        draft.bcc = "only+test@example.invalid; ".into();
        assert_eq!(
            draft.validate(true).unwrap()[2],
            ["only+test@example.invalid"]
        );
        draft.to = "ONLY+test@example.invalid".into();
        assert_eq!(draft.validate(false), Err(Invalid::Duplicate));
        for bad in [
            "a@b",
            "a..b@example.invalid",
            "x@-x.example",
            "a@example.invalid,,b@example.invalid",
            "a@example.invalid\r\nb@example.invalid",
        ] {
            draft.to = bad.into();
            assert_eq!(draft.validate(true), Err(Invalid::Address));
        }
    }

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
