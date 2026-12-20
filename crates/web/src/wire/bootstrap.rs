//! Validate the first-party read in place. Only operation metadata matters.
//! Never copy session headers or construct a replacement authenticated request.
use super::{Read, sort};
use crate::{StartupCheck, navigation::outlook_origin};
use serde_json::{Value, json};
use url::Url;

impl Read<'_> {
    pub(crate) fn validate_bootstrap(&self, request: &Value) -> Result<(), StartupCheck> {
        use StartupCheck::*;
        if !matches!(self, Self::Startup)
            || request["method"] != "POST"
            || request["hasPostData"] == true
            || !request["postData"].is_null()
            || !request["postDataEntries"].is_null()
        {
            return Err(MethodOrBody);
        }
        let url = request["url"]
            .as_str()
            .and_then(|s| Url::parse(s).ok())
            .ok_or(Endpoint)?;
        if !outlook_origin(&url)
            || url.path() != "/owa/startupdata.ashx"
            || url.fragment().is_some()
            || !mail_query(url.query().unwrap_or_default())
        {
            return Err(Endpoint);
        }
        let headers = request["headers"].as_object().ok_or(Action)?;
        let header = |key: &str, error: StartupCheck| {
            let mut values = headers
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case(key));
            let Some((_, value)) = values.next() else {
                return Ok(None);
            };
            if values.next().is_some() {
                return Err(error);
            }
            value.as_str().map(Some).ok_or(error)
        };
        for name in [
            "X-OWA-UrlPostData",
            "X-HTTP-Method-Override",
            "X-Method-Override",
            "X-HTTP-Method",
        ] {
            if header(name, Action)?.is_some() {
                return Err(Action);
            }
        }
        if header("Action", Action)? != Some("StartupData") {
            return Err(Action);
        }

        // The Mail entry script derives this number from the window height.
        // When no height is available the header is absent.
        if let Some(count) = header("X-Message-Count", Count)?
            && (count.len() != 2 || !matches!(count.parse::<u8>(), Ok(10..=25)))
        {
            return Err(Count);
        }
        // The client reads these independently from saved view preferences.
        // A fresh profile can legitimately have neither. Malformed settings
        // must never be treated as absent.
        let settings = |key, error| -> Result<Option<Value>, StartupCheck> {
            header(key, error)?
                .map(|s| {
                    if s.len() > 4096 {
                        return Err(error);
                    }
                    serde_json::from_str(s).map_err(|_| error)
                })
                .transpose()
        };
        if let Some(folders) = settings("folderParams", FolderSettings)? {
            let zone = zone(&folders).ok_or(FolderSettings)?;
            if folders != json!({"TimeZoneStr":zone,"FolderPaneBitFlags":2}) {
                return Err(FolderSettings);
            }
        }
        if let Some(messages) = settings("messageParams", MessageSettings)? {
            let zone = zone(&messages).ok_or(MessageSettings)?;
            if !matches!(messages["InboxReadingPanePosition"].as_u64(), Some(0..=3))
                || !messages["IsFocusedInboxOn"].is_boolean()
                || !messages["IsSenderScreeningSettingEnabled"].is_boolean()
                || messages
                    != json!({
                        "TimeZoneStr":zone, "BootWithConversationView":true,
                        "IsFocusedInboxOn":messages["IsFocusedInboxOn"],
                        "IsSenderScreeningSettingEnabled":messages["IsSenderScreeningSettingEnabled"],
                        "InboxReadingPanePosition":messages["InboxReadingPanePosition"],
                        "SortResults":sort("conversation:")
                    })
            {
                return Err(MessageSettings);
            }
        }
        Ok(())
    }
}

fn zone(settings: &Value) -> Option<&str> {
    settings["TimeZoneStr"]
        .as_str()
        .filter(|s| (1..=100).contains(&s.len()) && !s.chars().any(char::is_control))
}

fn mail_query(query: &str) -> bool {
    let mut mail = false;
    let mut counter = false;
    for part in query.split('&') {
        if !mail && part == "app=Mail" {
            mail = true;
        } else if !counter
            && part.strip_prefix("n=").is_some_and(|n| {
                (1..=20).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit())
            })
        {
            counter = true;
        } else {
            return false;
        }
    }
    mail
}
