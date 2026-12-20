use std::str::FromStr;

// Remote keys are opaque. Even a change of case can identify a different object.
macro_rules! identifier {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        pub struct $name(String);

        impl FromStr for $name {
            type Err = &'static str;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                if value.trim().is_empty() {
                    return Err(concat!("empty ", stringify!($name)));
                }
                Ok(Self(value.to_owned()))
            }
        }

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

identifier!(AccountId);
identifier!(AttachmentId);
identifier!(MailboxId);
identifier!(FolderId);
identifier!(ConversationId);
identifier!(ItemId);
identifier!(InternetMessageId);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_reject_blank_values_and_preserve_case() {
        assert!(" ".parse::<FolderId>().is_err());
        let id = "AbC+/=".parse::<ItemId>().unwrap();
        assert_eq!(id.as_str(), "AbC+/=");
        assert_ne!(id, "abc+/=".parse().unwrap());
    }
}
