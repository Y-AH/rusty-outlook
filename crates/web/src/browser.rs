//! Ephemeral Chromium helper used solely for interactive Microsoft sign-in
//! and MFA under ADR 0016. Captures the OAuth2 PKCE callback URL and Entra
//! session cookies over CDP, then immediately closes Chromium and deletes the
//! temporary profile directory.

use base64::prelude::*;
use serde_json::{Value, json};
use std::{
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
use url::Url;

use crate::{
    Error, Result,
    navigation::{Destination, denied, destination},
    pipe::Pipe,
    profile::Profile,
    vault::StoredCookie,
};

const INERT_POLICY: &str =
    "default-src 'none'; connect-src 'none'; base-uri 'none'; form-action 'none'";

pub(super) struct SignInCapture {
    pub(super) callback_url: Url,
    pub(super) cookies: Vec<StoredCookie>,
    pub(super) user_agent: Option<String>,
}

pub(super) struct Browser {
    pipe: Pipe,
    session: String,
}

fn field(data: &Value, key: &str) -> Result<String> {
    data[key].as_str().map(String::from).ok_or(Error::Browser)
}

impl Browser {
    pub(super) fn interactive_pkce(
        cancelled: Arc<AtomicBool>,
        authorize_url: &Url,
        redirect_uri: &Url,
        headless: bool,
    ) -> Result<SignInCapture> {
        let temp = tempfile::Builder::new()
            .prefix("rusty-outlook-signin-")
            .tempdir()
            .map_err(|_| Error::Profile)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o700));
        }
        let profile = Profile::at(&temp.path().join("rusty-outlook"))?;
        let pipe = Pipe::launch(profile, cancelled, headless)?;
        let mut browser = Self::attach(pipe)?;
        let user_agent = browser
            .pipe
            .call(None, "Browser.getVersion", json!({}))
            .ok()
            .and_then(|v| v["userAgent"].as_str().map(String::from))
            .filter(|ua| !ua.is_empty() && !ua.contains("HeadlessChrome"));

        browser.call("Page.enable", json!({}))?;
        browser.call("Network.enable", json!({}))?;
        let tree = browser.call("Page.getFrameTree", json!({}))?;
        let main_frame = field(&tree["frameTree"]["frame"], "id")?;
        browser.call("Network.setBypassServiceWorker", json!({"bypass":true}))?;
        browser.call("Network.setCacheDisabled", json!({"cacheDisabled":true}))?;
        let patterns = json!([
            {"urlPattern":"*","resourceType":"Document","requestStage":"Request"}
        ]);
        browser.call("Fetch.enable", json!({"patterns":patterns}))?;
        let nav = browser.pipe.send(
            Some(&browser.session),
            "Page.navigate",
            json!({"url": authorize_url.as_str()}),
        )?;

        let auth_origin = authorize_url.origin();
        let cb_origin = redirect_uri.origin();
        let cb_path = redirect_uri.path();
        let deadline = Instant::now() + Duration::from_secs(if headless { 15 } else { 900 });
        let mut fulfilled_callback = false;

        loop {
            let event = match browser.pipe.next(deadline) {
                Err(Error::Offline) if !headless => return Err(Error::LoginTimeout),
                result => result?,
            };
            if event["id"] == nav
                && (!event["result"]["errorText"].is_null() || !event["error"].is_null())
            {
                return Err(Error::Offline);
            }
            if !event["error"].is_null() {
                return Err(Error::Browser);
            }
            let p = &event["params"];
            match event["method"].as_str() {
                Some("Fetch.requestPaused") => {
                    let request = &p["requestId"];
                    if !p["responseErrorReason"].is_null() {
                        return Err(Error::Offline);
                    }
                    let raw_url = p["request"]["url"].as_str().ok_or(Error::Browser)?;
                    let main = p["frameId"] == main_frame;
                    if denied(raw_url) {
                        browser.block(request)?;
                        return Err(Error::AccessDenied);
                    }
                    if let Ok(parsed) = Url::parse(raw_url)
                        && main
                        && parsed.origin() == cb_origin
                        && parsed.path() == cb_path
                    {
                        fulfilled_callback = true;
                        browser.document(
                            request,
                            INERT_POLICY,
                            "<!doctype html><meta charset=utf-8><title>Rusty Outlook</title><p>Sign-in complete.</p>",
                        )?;
                        continue;
                    }
                    let allowed_loopback =
                        headless && Url::parse(raw_url).is_ok_and(|u| u.origin() == auth_origin);
                    if allowed_loopback {
                        browser.pipe.send(
                            Some(&browser.session),
                            "Fetch.continueRequest",
                            json!({"requestId": request}),
                        )?;
                        continue;
                    }
                    match destination(raw_url, true, main)? {
                        Destination::Login => {
                            browser.pipe.send(
                                Some(&browser.session),
                                "Fetch.continueRequest",
                                json!({"requestId": request}),
                            )?;
                        }
                        Destination::Outlook | Destination::Block => {
                            browser.block(request)?;
                        }
                    }
                }
                Some("Page.frameNavigated") if p["frame"]["parentId"].is_null() => {
                    let frame = &p["frame"];
                    let url = field(frame, "url")?;
                    if denied(&url) {
                        return Err(Error::AccessDenied);
                    }
                    if frame["unreachableUrl"].is_string() {
                        return Err(Error::Offline);
                    }
                    if frame["id"] != main_frame {
                        return Err(Error::Browser);
                    }
                    if fulfilled_callback {
                        break;
                    }
                }
                _ => (),
            }
        }

        let href = browser.call(
            "Runtime.evaluate",
            json!({"expression":"location.href","returnByValue":true}),
        )?;
        let callback_url = href["result"]["value"]
            .as_str()
            .and_then(|s| Url::parse(s).ok())
            .ok_or(Error::Protocol)?;

        let mut cookie_urls = vec![
            format!("{}/", auth_origin.ascii_serialization()),
            format!("{}/", cb_origin.ascii_serialization()),
        ];
        if !headless {
            cookie_urls.push("https://outlook.office.com/".into());
            cookie_urls.push("https://outlook.cloud.microsoft/".into());
        }
        let cdp_cookies = browser.call("Network.getCookies", json!({"urls": cookie_urls}))?;
        let mut cookies = Vec::new();
        for c in cdp_cookies["cookies"].as_array().into_iter().flatten() {
            let (Some(raw_domain), Some(name), Some(value)) = (
                c["domain"].as_str(),
                c["name"].as_str(),
                c["value"].as_str(),
            ) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let host_only = !raw_domain.starts_with('.');
            let domain = raw_domain.trim_start_matches('.').to_ascii_lowercase();
            let path = c["path"].as_str().unwrap_or("/").to_owned();
            let expires_at = c["expires"]
                .as_f64()
                .filter(|e| *e > 0.0 && e.is_finite())
                .map(|e| e as i64);
            cookies.push(StoredCookie {
                domain,
                path,
                name: name.to_owned(),
                value: value.to_owned(),
                expires_at,
                secure: c["secure"].as_bool().unwrap_or(false),
                http_only: c["httpOnly"].as_bool().unwrap_or(false),
                host_only,
            });
        }
        // Drop `browser` before `temp` so Chromium exits cleanly before the
        // ephemeral profile directory is deleted.
        drop(browser);
        Ok(SignInCapture {
            callback_url,
            cookies,
            user_agent,
        })
    }

    fn attach(mut pipe: Pipe) -> Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let target = loop {
            let result = pipe.call(None, "Target.getTargets", json!({}))?;
            let mut pages = result["targetInfos"]
                .as_array()
                .ok_or(Error::Browser)?
                .iter()
                .filter(|t| t["type"] == "page");
            if let Some(info) = pages.next() {
                if pages.next().is_some() || info["url"] != "about:blank" {
                    return Err(Error::Browser);
                }
                break field(info, "targetId")?;
            }
            if Instant::now() >= deadline {
                return Err(Error::Browser);
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        pipe.watch_pages(&target)?;
        let result = pipe.call(
            None,
            "Target.attachToTarget",
            json!({"targetId":target,"flatten":true}),
        )?;
        let session = field(&result, "sessionId")?;
        pipe.call(
            Some(&session),
            "Target.setAutoAttach",
            json!({
                "autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true,
                "filter":[{"type":"page"}]
            }),
        )?;
        Ok(Self { pipe, session })
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.pipe.call(Some(&self.session), method, params)
    }

    fn block(&mut self, request: &Value) -> Result<()> {
        self.pipe.send(
            Some(&self.session),
            "Fetch.failRequest",
            json!({"requestId":request,"errorReason":"BlockedByClient"}),
        )?;
        Ok(())
    }

    fn document(&mut self, request: &Value, policy: &str, body: &str) -> Result<()> {
        let document = json!({
            "requestId":request,"responseCode":200,
            "responseHeaders":[
                {"name":"Content-Type","value":"text/html; charset=utf-8"},
                {"name":"Cache-Control","value":"no-store"},
                {"name":"Content-Security-Policy","value":policy}
            ],"body":BASE64_STANDARD.encode(body)
        });
        self.pipe
            .send(Some(&self.session), "Fetch.fulfillRequest", document)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{Pkce, parse_callback};
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    #[test]
    #[ignore = "requires installed Chrome or Chromium and loopback"]
    fn interactive_pkce_captures_fragment_code_and_cookies_then_closes_browser() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let pkce = Pkce::generate().unwrap();
        let redirect_uri = Url::parse(&format!("{base}/mail/")).unwrap();
        let authorize_url = pkce
            .authorize_url(
                &base,
                "common",
                redirect_uri.as_str(),
                Some("select_account"),
                None,
            )
            .unwrap();
        let expected_state = pkce.state.clone();
        let base_for_server = base.clone();
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = conn.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.starts_with("GET /common/oauth2/v2.0/authorize?"));
            write!(
                conn,
                "HTTP/1.1 302 Found\r\nSet-Cookie: ESTSAUTHPERSISTENT=synthetic-90d; Path=/; HttpOnly\r\nLocation: {base_for_server}/mail/#code=synthetic-auth-code&state={expected_state}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
            )
            .unwrap();
        });

        let capture = Browser::interactive_pkce(
            Arc::new(AtomicBool::new(false)),
            &authorize_url,
            &redirect_uri,
            true,
        )
        .unwrap();
        server.join().unwrap();

        assert_eq!(
            parse_callback(&capture.callback_url, &pkce.state).unwrap(),
            "synthetic-auth-code"
        );
        assert!(
            capture
                .cookies
                .iter()
                .any(|c| c.name == "ESTSAUTHPERSISTENT" && c.value == "synthetic-90d")
        );
    }
}
