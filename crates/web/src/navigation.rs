//! Navigation policy for the dedicated sign-in tab. No browser control or service calls.
use crate::{Error, Result};
use serde_json::Value;
use url::Url;

pub(super) const START: &str = "https://outlook.office.com/owa/";
// Exact Microsoft sign-in origins only. Chrome handles the choice of
// authenticator, including phone passkeys. No WebAuthn interception.
const LOGIN_ORIGINS: &[&str] = &[
    "https://login.microsoftonline.com",
    "https://login.microsoft.com",
    "https://login.live.com",
    "https://login.windows.net",
    "https://device.login.microsoftonline.com",
    "https://logincert.microsoftonline.com",
    "https://autologon.microsoftazuread-sso.com",
    "https://loginex.microsoftonline.com",
    "https://login-us.microsoftonline.com",
    "https://login.microsoftonline-p.com",
];

// Intersect with the site's own policy on the Outlook bootstrap only.
// The typed adapter separately checks the sole permitted startup POST.
pub(super) fn boot_policy() -> String {
    let login = LOGIN_ORIGINS.join(" ");
    format!(
        concat!(
            "default-src 'none'; base-uri 'self'; worker-src 'none'; ",
            "script-src 'unsafe-inline' https://res.public.onecdn.static.microsoft https://res.cdn.office.net; ",
            "style-src 'unsafe-inline' https://res.public.onecdn.static.microsoft; ",
            "frame-src {0}; form-action {0}; connect-src {0} ",
            "https://res.public.onecdn.static.microsoft https://res.cdn.office.net ",
            "https://outlook.office.com/owa/startupdata.ashx https://outlook.cloud.microsoft/owa/startupdata.ashx"
        ),
        login
    )
}

pub(super) fn login_document(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        u.scheme() == "https"
            && u.username().is_empty()
            && u.password().is_none()
            && LOGIN_ORIGINS.contains(&u.origin().ascii_serialization().as_str())
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Destination {
    Login,
    Outlook,
    Block,
}

pub(super) fn destination(
    url: &str,
    document: bool,
    main: bool,
    interactive: bool,
) -> Result<Destination> {
    if denied(url) {
        return Err(Error::AccessDenied);
    }
    if !document {
        return Ok(Destination::Block);
    }
    if login_document(url) {
        return Ok(Destination::Login);
    }
    if (main && landing(url)) || (interactive && callback(url)) {
        return Ok(Destination::Outlook);
    }
    // An optional frame cannot take down the top-level login page.
    // It is still denied, including any embedded mailbox document.
    if !main {
        return Ok(Destination::Block);
    }
    if Url::parse(url).is_ok_and(|u| outlook_origin(&u)) {
        Err(Error::OutlookDestination)
    } else {
        Err(Error::LoginDestination)
    }
}

pub(super) fn denied(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        u.query_pairs()
            .chain(url::form_urlencoded::parse(
                u.fragment().unwrap_or_default().as_bytes(),
            ))
            .any(|(k, v)| k == "error" && v == "access_denied")
    })
}

pub(super) fn callback(url: &str) -> bool {
    outlook_path(url, "/mail/oauthRedirect.html")
}

pub(super) fn landing(url: &str) -> bool {
    ["/owa/", "/mail/", "/owa", "/mail", "/mail/inbox"]
        .iter()
        .any(|path| outlook_path(url, path))
}

pub(super) fn outlook_origin(url: &Url) -> bool {
    url.scheme() == "https"
        && matches!(
            url.origin().ascii_serialization().as_str(),
            "https://outlook.office.com" | "https://outlook.cloud.microsoft"
        )
        && url.username().is_empty()
        && url.password().is_none()
}

fn outlook_path(url: &str, path: &str) -> bool {
    Url::parse(url).is_ok_and(|url| outlook_origin(&url) && url.path() == path)
}

// Keep the origin selected by the top-level Outlook document. Never carry
// through a login query or fragment, or use a subframe as a handoff signal.
pub(super) fn handoff(request: &Value, main_frame: &str, origin: Option<&str>) -> Option<String> {
    if request["frameId"] != main_frame
        || request["request"]["method"] != "POST"
        || !matches!(request["resourceType"].as_str(), Some("Fetch" | "XHR"))
    {
        return None;
    }
    let url = Url::parse(request["request"]["url"].as_str()?).ok()?;
    let origin = origin?;
    (outlook_origin(&url)
        && url.path() == "/owa/startupdata.ashx"
        && url.origin().ascii_serialization() == origin)
        .then(|| format!("{origin}/owa/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_landing_only() {
        assert!(landing(START));
        assert!(denied(
            "https://outlook.office.com/mail/#error=access_denied"
        ));
        assert!(denied(
            "https://login.microsoftonline.com/?error=access_denied"
        ));
        assert!(!callback("https://evil.invalid/mail/oauthRedirect.html"));
        assert!(!login_document("https://login.live.com.evil.invalid"));
        assert!(login_document("https://login.microsoftonline.com/"));
        assert!(!landing(
            "https://outlook.office.com/owa/service.svc?action=CreateItem"
        ));
        assert!(landing("https://outlook.office.com/mail/"));
        assert!(landing("https://outlook.cloud.microsoft/mail/"));
        for url in [
            "http://outlook.office.com/mail/",
            "https://outlook.office.com.evil.invalid/mail/",
            "https://outlook.office.com@evil.invalid/mail/",
            "https://outlook.office.com:8443/owa/",
            "https://outlook.office.com/mail/other/",
            "https://outlook.office.com/owa/service.svc",
        ] {
            assert!(!landing(url));
        }
    }

    #[test]
    fn browser_authentication_routes_are_distinct_from_mailbox_access() {
        for origin in LOGIN_ORIGINS {
            let url = format!("{origin}/common/login");
            for main in [true, false] {
                assert_eq!(destination(&url, true, main, true), Ok(Destination::Login));
            }
            assert!(!landing(&url));
            assert!(boot_policy().contains(origin));
        }
        for bad in [
            "https://login.microsoft.com.evil.invalid/",
            "http://login.microsoft.com/",
            "blob:https://login.microsoft.com/object",
            "https://user@login.microsoft.com/",
            "https://login.microsoft.com:8443/",
            "https://untrusted.invalid/",
        ] {
            assert_eq!(
                destination(bad, true, true, true),
                Err(Error::LoginDestination)
            );
            assert_eq!(destination(bad, true, false, true), Ok(Destination::Block));
        }
        assert_eq!(
            destination(START, true, false, true),
            Ok(Destination::Block)
        );
        assert_eq!(
            destination(START, true, true, true),
            Ok(Destination::Outlook)
        );
        assert_eq!(
            destination(
                "https://login.microsoft.com/?error=access_denied",
                true,
                true,
                true
            ),
            Err(Error::AccessDenied)
        );
        let mutation = "https://outlook.office.com/owa/service.svc?action=UpdateItem";
        assert_eq!(
            destination(mutation, true, true, true),
            Err(Error::OutlookDestination)
        );
        assert_eq!(
            destination(mutation, false, true, true),
            Ok(Destination::Block)
        );
        assert_eq!(
            destination(
                "https://outlook.office.com/owa/startupdata.ashx",
                false,
                true,
                true
            ),
            Ok(Destination::Block)
        );
    }

    #[test]
    fn handoff_requires_top_level_same_origin_startup_post() {
        let mut request = json!({
            "frameId":"main","resourceType":"Fetch",
            "request":{"method":"POST","url":"https://outlook.cloud.microsoft/owa/startupdata.ashx?app=Mail"}
        });
        let origin = Some("https://outlook.cloud.microsoft");
        assert_eq!(
            handoff(&request, "main", origin).as_deref(),
            Some("https://outlook.cloud.microsoft/owa/")
        );
        assert_eq!(handoff(&request, "sub", origin), None);
        assert_eq!(handoff(&request, "main", None), None);
        assert_eq!(
            handoff(&request, "main", Some("https://outlook.office.com")),
            None
        );
        request["resourceType"] = json!("Document");
        assert_eq!(handoff(&request, "main", origin), None);
        request["resourceType"] = json!("XHR");
        request["request"]["method"] = json!("GET");
        assert_eq!(handoff(&request, "main", origin), None);
        request["request"]["method"] = json!("POST");
        request["request"]["url"] =
            json!("https://outlook.cloud.microsoft/owa/service.svc?action=UpdateItem");
        assert_eq!(handoff(&request, "main", origin), None);
    }
}
