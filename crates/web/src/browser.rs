use base64::prelude::*;
use serde_json::{Value, json};
use std::{
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
use url::Url;

use crate::navigation::{
    Destination, boot_policy, callback, denied, destination, handoff, landing, outlook_origin,
};
use crate::{
    Error, Read, Result, Startup, Transport, pipe::Pipe, profile::Profile, vault::StoredCookie,
    wire,
};

pub(super) struct SignInCapture {
    pub(super) callback_url: Url,
    pub(super) cookies: Vec<StoredCookie>,
    pub(super) user_agent: Option<String>,
}

const LANDING: &str = "<!doctype html><meta charset=utf-8><title>Rusty Outlook</title><p>Rusty Outlook is checking this session. You can return to the app.</p>";
const INERT_POLICY: &str =
    "default-src 'none'; connect-src 'self'; base-uri 'none'; form-action 'none'";
const SERVICE_PREFER: &str =
    r#"IdType="ImmutableId", exchange.behavior="IncludeThirdPartyOnlineMeetingProviders""#;

#[derive(Clone, PartialEq, Eq)]
struct SessionAuth {
    origin: String,
    authorization: String,
    anchor: Option<String>,
    session: Option<String>,
    client_version: Option<String>,
}

fn visible(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && value.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

// Copy only the application authorization and routing context that the
// browser itself attached to the verified startup POST. Keep it in memory
// for this origin and session only. Never log, persist or transfer it.
fn capture_auth(request: &Value, url: &str) -> Option<SessionAuth> {
    let url = Url::parse(url).ok()?;
    if !outlook_origin(&url) {
        return None;
    }
    let headers = request["headers"].as_object()?;
    let header = |name: &str| -> Option<Option<&str>> {
        let mut values = headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name));
        let (_, value) = values.next()?;
        if values.next().is_some() {
            return None;
        }
        Some(value.as_str())
    };
    let authorization = header("Authorization")??;
    let token = authorization.strip_prefix("Bearer ")?;
    if !(16..=64 * 1024).contains(&token.len()) || !visible(token, 64 * 1024) {
        return None;
    }
    let optional = |name: &str, max: usize| -> Option<String> {
        header(name)?
            .filter(|value| visible(value, max))
            .map(String::from)
    };
    Some(SessionAuth {
        origin: url.origin().ascii_serialization(),
        authorization: authorization.into(),
        anchor: optional("X-AnchorMailbox", 1024),
        session: optional("X-OWA-SessionId", 256),
        client_version: optional("X-Client-Version", 64),
    })
}

fn attach_auth(mut request: Value, auth: Option<&SessionAuth>) -> Value {
    let Some(auth) = auth else {
        return request;
    };
    request["origin"] = Value::String(auth.origin.clone());
    if !request["headers"].is_object() {
        request["headers"] = json!({});
    }
    let headers = request["headers"].as_object_mut().expect("headers object");
    headers.insert(
        "Authorization".into(),
        Value::String(auth.authorization.clone()),
    );
    headers.insert("Prefer".into(), Value::String(SERVICE_PREFER.into()));
    headers.insert("X-Req-Source".into(), json!("Mail"));
    if let Some(value) = &auth.anchor {
        headers.insert("X-AnchorMailbox".into(), Value::String(value.clone()));
    }
    if let Some(value) = &auth.session {
        headers.insert("X-OWA-SessionId".into(), Value::String(value.clone()));
    }
    if let Some(value) = &auth.client_version {
        headers.insert("X-Client-Version".into(), Value::String(value.clone()));
    }
    request
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Navigation {
    Initial,
    Recheck,
    #[cfg(test)]
    Synthetic,
}

pub(super) struct Browser {
    pipe: Pipe,
    session: String,
    target: String,
    context: u64,
    auth: Option<SessionAuth>,
    headless: bool,
}

fn field(data: &Value, key: &str) -> Result<String> {
    data[key].as_str().map(String::from).ok_or(Error::Browser)
}

fn status(code: u64) -> Result<()> {
    match code {
        200 => Ok(()),
        0 | 301 | 302 | 303 | 307 | 308 | 401 | 440 => Err(Error::Expired),
        403 | 451 => Err(Error::AccessDenied),
        408 | 500..=599 => Err(Error::Offline),
        100..=599 => Err(Error::Http(code as u16)),
        _ => Err(Error::Protocol),
    }
}

fn startup_status(code: u64) -> Result<()> {
    match code {
        401 => Err(Error::StartupUnauthorized),
        440 => Err(Error::StartupExpired),
        0 | 301 | 302 | 303 | 307 | 308 => Err(Error::StartupRedirect),
        _ => status(code),
    }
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
        // Drop `browser` before `temp` so Chrome shuts down cleanly before the
        // ephemeral profile directory is deleted.
        drop(browser);
        Ok(SignInCapture {
            callback_url,
            cookies,
            user_agent,
        })
    }

    #[allow(dead_code)]
    pub fn open(cancelled: Arc<AtomicBool>, headless: bool) -> Result<Self> {
        let pipe = Pipe::launch(Profile::open()?, cancelled, headless)?;
        let mut browser = Self::attach(pipe)?;
        browser.headless = headless;
        Ok(browser)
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
        // Refuse independently opened pages as well as popup targets.
        pipe.watch_pages(&target)?;
        let result = pipe.call(
            None,
            "Target.attachToTarget",
            json!({"targetId":target,"flatten":true}),
        )?;
        let session = field(&result, "sessionId")?;
        // Pause popup pages before script execution. A second target is
        // outside our single-document authentication boundary.
        pipe.call(
            Some(&session),
            "Target.setAutoAttach",
            json!({
                "autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true,
                "filter":[{"type":"page"}]
            }),
        )?;
        Ok(Self {
            pipe,
            session,
            target,
            context: 0,
            auth: None,
            headless: true,
        })
    }

    #[allow(dead_code)]
    pub(super) fn connected(&self) -> Result<()> {
        self.pipe.profile().clear_prompt()
    }

    #[allow(dead_code)]
    pub(super) fn minimize(&mut self) {
        let Ok(result) = self.pipe.call(
            None,
            "Browser.getWindowForTarget",
            json!({"targetId":self.target}),
        ) else {
            return;
        };
        if let Some(id) = result["windowId"].as_i64() {
            let _ = self.pipe.call(
                None,
                "Browser.setWindowBounds",
                json!({"windowId":id,"bounds":{"windowState":"minimized"}}),
            );
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.pipe.call(Some(&self.session), method, params)
    }

    // Both launch modes use the same guarded Mail entry. Never start a
    // second navigation to recover from a login or authorization failure.
    fn bootstrap(&mut self, mode: Navigation) -> Result<Startup> {
        match self.sign_in(mode) {
            Ok(startup) => startup.ok_or(Error::StartupResponse),
            Err(
                e @ (Error::InteractionRequired
                | Error::LoginTimeout
                | Error::StartupExpired
                | Error::Expired),
            ) => {
                self.pipe.profile().record_prompt()?;
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    fn sign_in(&mut self, mode: Navigation) -> Result<Option<Startup>> {
        // Never reuse authorization across a new navigation or account check.
        self.auth = None;
        let (start, synthetic) = match mode {
            Navigation::Initial | Navigation::Recheck => {
                ("https://outlook.office.com/mail/", false)
            }
            #[cfg(test)]
            Navigation::Synthetic => ("https://outlook.cloud.microsoft/mail/?synthetic=1", true),
        };
        self.call("Page.enable", json!({}))?;
        let tree = self.call("Page.getFrameTree", json!({}))?;
        let main_frame = field(&tree["frameTree"]["frame"], "id")?;
        self.call("Network.setBypassServiceWorker", json!({"bypass":true}))?;
        self.call("Network.setCacheDisabled", json!({"cacheDisabled":true}))?;
        // Let Chromium follow the interactive authentication redirects. Replace
        // the final document *before* Outlook scripts can render or select mail.
        // Inspect the destination before dispatch, including form submissions,
        // redirects and non-document requests from the bootstrap.
        let patterns = json!([
            {"urlPattern":"*","resourceType":"Document","requestStage":"Request"},
            {"urlPattern":"https://outlook.office.com/*","requestStage":"Request"},
            {"urlPattern":"https://outlook.cloud.microsoft/*","requestStage":"Request"}
        ]);
        self.call("Fetch.enable", json!({"patterns":patterns}))?;
        let mut nav = self
            .pipe
            .send(Some(&self.session), "Page.navigate", json!({"url":start}))?;
        let deadline = Instant::now()
            + Duration::from_secs(if synthetic {
                10
            } else if self.headless || mode == Navigation::Recheck {
                45
            } else {
                900
            });
        let mut login_deadline = None;
        let mut stage_deadline = Instant::now() + Duration::from_secs(45);
        let mut bootstrap_origin = None;
        let mut local_landing = None;
        let mut startup = None;
        let mut parked = false;
        let frame = loop {
            // A Microsoft redirect can complete silently. Only a login page
            // that stays open needs an interactive browser.
            let event = match self
                .pipe
                .next(login_deadline.unwrap_or(deadline.min(stage_deadline)))
            {
                Err(Error::Offline) if login_deadline.is_some() => {
                    return Err(Error::InteractionRequired);
                }
                Err(Error::Offline) if bootstrap_origin.is_some() => {
                    return Err(Error::BootstrapTimeout);
                }
                Err(Error::Offline) if stage_deadline == deadline && !self.headless => {
                    return Err(Error::LoginTimeout);
                }
                result => result?,
            };
            if event["id"] == nav
                && (!event["result"]["errorText"].is_null() || !event["error"].is_null())
            {
                return Err(Error::Offline);
            }
            let p = &event["params"];
            if !event["error"].is_null() {
                return Err(Error::Browser);
            }
            match event["method"].as_str() {
                Some("Fetch.requestPaused") => {
                    let request = &p["requestId"];
                    if !p["responseErrorReason"].is_null() {
                        return Err(Error::Offline);
                    }
                    let url = p["request"]["url"].as_str().ok_or(Error::Browser)?;
                    let doc = p["resourceType"] == "Document";
                    let main = p["frameId"] == main_frame;
                    let pending = p["responseStatusCode"].is_null();
                    if let Some(target) = &local_landing {
                        // Only the exact local handoff may replace Mail.
                        if parked
                            || !pending
                            || !main
                            || !doc
                            || url != target
                            || p["request"]["method"] != "GET"
                        {
                            self.block(request)?;
                            continue;
                        }
                        self.document(request, INERT_POLICY, LANDING)?;
                        parked = true;
                    } else if pending {
                        #[cfg(test)]
                        if synthetic && main && doc && url == start {
                            self.document(
                                request,
                                &boot_policy(),
                                r#"<script>
                                fetch('/owa/startupdata.ashx?app=Mail', {method:'POST'})
                            </script>"#,
                            )?;
                            continue;
                        }
                        let route = destination(url, doc, main)?;
                        if mode == Navigation::Recheck && main && route == Destination::Login {
                            return Err(Error::InteractionRequired);
                        }
                        if !synthetic && route != Destination::Block {
                            self.pipe.send(
                                Some(&self.session),
                                "Fetch.continueRequest",
                                json!({"requestId":request,"interceptResponse":route==Destination::Outlook}),
                            )?;
                            continue;
                        }
                        if let Some(target) = handoff(p, &main_frame, bootstrap_origin.as_deref()) {
                            if synthetic {
                                self.block(request)?;
                            } else {
                                if let Err(check) = Read::Startup.validate_bootstrap(&p["request"])
                                {
                                    self.block(request)?;
                                    return Err(Error::StartupRequest(check));
                                }
                                self.auth = capture_auth(&p["request"], url);
                                startup = Some(self.receive_startup(request, &main_frame)?);
                            }
                            nav = self.pipe.send(
                                Some(&self.session),
                                "Page.navigate",
                                json!({"url":target}),
                            )?;
                            local_landing = Some(target);
                        } else {
                            self.block(request)?;
                        }
                        continue;
                    } else {
                        self.continue_outlook(p, url)?;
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
                    if crate::navigation::login_document(&url) {
                        if self.headless {
                            login_deadline.get_or_insert(Instant::now() + Duration::from_secs(8));
                        } else {
                            stage_deadline = deadline;
                        }
                    } else {
                        login_deadline = None;
                        stage_deadline = Instant::now() + Duration::from_secs(45);
                    }
                    if frame["id"] != main_frame {
                        return Err(Error::Browser);
                    }
                    if parked && landing(&url) && local_landing.as_ref() == Some(&url) {
                        break main_frame;
                    }
                    bootstrap_origin = if landing(&url) {
                        Some(
                            Url::parse(&url)
                                .map_err(|_| Error::Protocol)?
                                .origin()
                                .ascii_serialization(),
                        )
                    } else {
                        None
                    };
                }
                _ => (),
            }
        };
        // A reload must never substitute the full mail UI for this document.
        let documents =
            json!({"urlPattern":"*","resourceType":"Document","requestStage":"Request"});
        self.call("Fetch.enable", json!({"patterns":[documents]}))?;
        let world = self.call(
            "Page.createIsolatedWorld",
            json!({"frameId":frame,"worldName":"rusty-outlook"}),
        )?;
        self.context = world["executionContextId"].as_u64().ok_or(Error::Browser)?;
        Ok(startup)
    }

    // Continue the browser's own verified read unchanged, exactly once.
    // Pause the reply before the web client can see it, even on redirects.
    fn receive_startup(&mut self, request: &Value, main: &str) -> Result<Startup> {
        self.pipe.send(
            Some(&self.session),
            "Fetch.continueRequest",
            json!({"requestId":request,"interceptResponse":true}),
        )?;
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut body_command = None;
        loop {
            let event = self.pipe.next(deadline)?;
            if !event["error"].is_null() {
                return Err(Error::Browser);
            }
            if body_command.is_some_and(|id: u64| event["id"] == id) {
                self.block(request)?;
                return decode_startup(&event["result"]);
            }
            let p = &event["params"];
            match event["method"].as_str() {
                Some("Page.frameNavigated") if p["frame"]["parentId"].is_null() => {
                    return Err(Error::Expired);
                }
                Some("Fetch.requestPaused") if p["requestId"] == *request => {
                    if body_command.is_some()
                        || p["frameId"] != main
                        || event["sessionId"] != self.session
                    {
                        return Err(Error::Identity);
                    }
                    let result = if p["responseErrorReason"].is_null() {
                        p["responseStatusCode"]
                            .as_u64()
                            .ok_or(Error::StartupResponse)
                            .and_then(startup_status)
                    } else {
                        Err(Error::Offline)
                    };
                    if let Err(error) = result {
                        self.block(request)?;
                        return Err(error);
                    }
                    body_command = Some(self.pipe.send(
                        Some(&self.session),
                        "Fetch.getResponseBody",
                        json!({"requestId":request}),
                    )?);
                }
                Some("Fetch.requestPaused") => self.block(&p["requestId"])?,
                _ => (),
            }
        }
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

    fn continue_outlook(&mut self, p: &Value, url: &str) -> Result<()> {
        let code = p["responseStatusCode"].as_u64().ok_or(Error::Protocol)?;
        let request = &p["requestId"];
        if matches!(code, 301 | 302 | 303 | 307 | 308) {
            self.pipe.send(
                Some(&self.session),
                "Fetch.continueRequest",
                json!({"requestId":request}),
            )?;
            return Ok(());
        }
        status(code)?;
        if !(landing(url) || callback(url)) {
            return Err(Error::OutlookDestination);
        }
        let mut headers = p["responseHeaders"]
            .as_array()
            .ok_or(Error::Protocol)?
            .clone();
        headers.push(json!({"name":"Content-Security-Policy","value":boot_policy()}));
        self.pipe.send(
            Some(&self.session),
            "Fetch.continueResponse",
            json!({"requestId":request,"responseCode":200,"responseHeaders":headers}),
        )?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn alive(&mut self) -> Result<()> {
        let result = self.call(
            "Runtime.evaluate",
            json!({"expression":"['https://outlook.office.com','https://outlook.cloud.microsoft'].includes(location.origin)",
            "contextId":self.context,"returnByValue":true}),
        )?;
        if result["result"]["value"] != true {
            return Err(Error::Expired);
        }
        Ok(())
    }

    fn fetch(&mut self, read: Read<'_>, check: fn(u64) -> Result<()>) -> Result<Value> {
        self.dispatch(read.request(), check)
    }

    fn dispatch(&mut self, request: Value, check: fn(u64) -> Result<()>) -> Result<Value> {
        let request = attach_auth(request, self.auth.as_ref());
        let mut result = self.call(
            "Runtime.callFunctionOn",
            json!({
                "functionDeclaration":include_str!("read.js"),
                "executionContextId":self.context,
                "arguments":[{"value":request}],"awaitPromise":true,"returnByValue":true,
            }),
        )?;
        let reply = &mut result["result"]["value"];
        if reply["invalidOrigin"] == true {
            return Err(Error::OutlookDestination);
        }
        if reply["offline"] == true {
            return Err(Error::Offline);
        }
        let code = reply["status"].as_u64().ok_or(Error::Protocol)?;
        check(code)?;
        if reply["data"].is_null() {
            return Err(Error::Protocol);
        }
        Ok(reply["data"].take())
    }
}

impl Transport for Browser {
    fn compose(&mut self, request: wire::compose::Operation<'_>) -> Result<Value> {
        self.dispatch(request.request()?, status)
    }

    fn move_conversation(
        &mut self,
        change: &crate::MoveConversation,
        folder: &outlook_core::FolderId,
    ) -> Result<Value> {
        self.dispatch(change.request(folder), status)
    }

    fn write_read_state(
        &mut self,
        change: &crate::SetRead,
        folder: &outlook_core::FolderId,
    ) -> Result<Value> {
        self.dispatch(change.request(folder), status)
    }

    fn startup(&mut self) -> Result<Startup> {
        self.bootstrap(Navigation::Initial)
    }

    fn recheck(&mut self) -> Result<Startup> {
        self.bootstrap(Navigation::Recheck)
    }

    fn read(&mut self, read: Read<'_>) -> Result<Value> {
        if matches!(read, Read::Startup) {
            self.fetch(read, status)
        } else {
            self.fetch(read, |code| match code {
                401 => Err(Error::Http(401)),
                _ => status(code),
            })
        }
    }
}

// Parse only as JSON, including application/x-javascript responses. No
// script execution, browser storage, HTML rendering or logging of this frame.
fn decode_startup(response: &Value) -> Result<Startup> {
    let body = response["body"].as_str().ok_or(Error::StartupResponse)?;
    if body.len() > 12 * 1024 * 1024 {
        return Err(Error::StartupResponse);
    }
    let decoded;
    let bytes = match response["base64Encoded"].as_bool() {
        Some(true) => {
            decoded = BASE64_STANDARD
                .decode(body)
                .map_err(|_| Error::StartupResponse)?;
            decoded.as_slice()
        }
        Some(false) => body.as_bytes(),
        None => return Err(Error::StartupResponse),
    };
    let data: Value = serde_json::from_slice(bytes).map_err(|_| Error::StartupResponse)?;
    let startup = wire::startup(&data)?;
    let page = startup.bundled.as_ref().ok_or(Error::InboxResponse)?;
    if page.rows.len() > 25 {
        return Err(Error::InboxResponse);
    }
    Ok(startup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_only_validated_browser_session_authorization_for_outlook() {
        let request = json!({"headers":{
            "authorization":"Bearer synthetic-token-0123456789",
            "x-anchormailbox":"smtp:alex@example.invalid",
            "x-owa-sessionid":"11111111-1111-1111-1111-111111111111",
            "x-client-version":"20261211008.07"
        }});
        let url = "https://outlook.cloud.microsoft/owa/startupdata.ashx?app=Mail";
        let auth = capture_auth(&request, url).unwrap();
        assert_eq!(auth.origin, "https://outlook.cloud.microsoft");
        assert_eq!(auth.authorization, "Bearer synthetic-token-0123456789");
        assert_eq!(auth.anchor.as_deref(), Some("smtp:alex@example.invalid"));
        assert_eq!(
            auth.session.as_deref(),
            Some("11111111-1111-1111-1111-111111111111")
        );
        assert_eq!(auth.client_version.as_deref(), Some("20261211008.07"));

        assert!(capture_auth(&request, "https://example.invalid/owa/").is_none());
        for authorization in [
            "",
            "Basic abcdefghijklmnop",
            "Bearer ",
            "Bearer short",
            "Bearer valid-token\r\nX-Evil: yes",
            "Bearer two parts",
        ] {
            let mut bad = request.clone();
            bad["headers"]["authorization"] = json!(authorization);
            assert!(capture_auth(&bad, url).is_none(), "{authorization:?}");
        }
        let mut duplicate = request.clone();
        duplicate["headers"]["Authorization"] = duplicate["headers"]["authorization"].clone();
        assert!(capture_auth(&duplicate, url).is_none());
    }

    #[test]
    fn copies_browser_authorization_headers_onto_typed_reads_only_in_memory() {
        let auth = SessionAuth {
            origin: "https://outlook.cloud.microsoft".into(),
            authorization: "Bearer synthetic-token-0123456789".into(),
            anchor: Some("smtp:alex@example.invalid".into()),
            session: Some("11111111-1111-1111-1111-111111111111".into()),
            client_version: Some("20261211008.07".into()),
        };
        let request = attach_auth(
            Read::Thread(&"Ab".parse().unwrap(), None).request(),
            Some(&auth),
        );
        assert_eq!(request["origin"], "https://outlook.cloud.microsoft");
        assert_eq!(
            request["headers"]["Authorization"],
            "Bearer synthetic-token-0123456789"
        );
        assert_eq!(
            request["headers"]["X-AnchorMailbox"],
            "smtp:alex@example.invalid"
        );
        assert_eq!(request["headers"]["X-Req-Source"], "Mail");
        assert_eq!(request["headers"]["Prefer"], SERVICE_PREFER);
        assert!(request["headers"]["X-OWA-SessionId"].is_string());
        assert!(request["headers"]["X-Client-Version"].is_string());
        assert_eq!(
            read_request_without_auth(Read::Thread(&"Ab".parse().unwrap(), None)),
            Read::Thread(&"Ab".parse().unwrap(), None).request()
        );
    }

    fn read_request_without_auth(read: Read<'_>) -> Value {
        attach_auth(read.request(), None)
    }

    #[test]
    fn startup_body_must_be_json_with_a_bounded_inbox() {
        let mut data = crate::tests::bundled();
        let body = BASE64_STANDARD.encode(data.to_string());
        let decoded = decode_startup(&json!({"body":body, "base64Encoded":true})).unwrap();
        assert_eq!(decoded.bundled.unwrap().rows.len(), 2);
        for text in ["not JSON", "<script>throw Error()</script>", "{}"] {
            assert!(decode_startup(&json!({"body":text,"base64Encoded":false})).is_err());
        }
        let rows = &mut data["findConversation"]["Body"]["Conversations"];
        let first = rows[0].clone();
        *rows = json!(vec![first; 26]);
        data["findConversation"]["Body"]["TotalConversationsInView"] = json!(26);
        assert!(matches!(
            decode_startup(&json!({"body":data.to_string(),"base64Encoded":false})),
            Err(Error::InboxResponse)
        ));
    }

    #[test]
    fn denial_expiry_and_transient_errors_are_distinct() {
        assert_eq!(startup_status(401), Err(Error::StartupUnauthorized));
        assert_eq!(startup_status(440), Err(Error::StartupExpired));
        assert_eq!(startup_status(0), Err(Error::StartupRedirect));
        assert_eq!(startup_status(403), Err(Error::AccessDenied));
        assert_eq!(startup_status(429), Err(Error::Http(429)));
        assert_eq!(status(403), Err(Error::AccessDenied));
        for code in [0, 302, 401, 440] {
            assert_eq!(status(code), Err(Error::Expired));
        }
        for code in [408, 503] {
            assert_eq!(status(code), Err(Error::Offline));
        }
        assert_eq!(status(429), Err(Error::Http(429)));
        assert_eq!(status(417), Err(Error::Http(417)));
    }

    #[test]
    #[ignore = "requires installed Chrome or Chromium, intercepts navigation before network"]
    fn private_chrome_pipe_and_restart() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("rusty-outlook");
        for launch in 0..2 {
            let profile = Profile::at(&root).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let pipe = Pipe::launch(profile, stop.clone(), true).unwrap();
            let mut browser = Browser::attach(pipe).unwrap();
            browser.sign_in(Navigation::Synthetic).unwrap();
            browser.alive().unwrap();
            let parked = browser.call("Runtime.evaluate",json!({
                "expression":"location.href === 'https://outlook.cloud.microsoft/owa/' && document.title === 'Rusty Outlook' && !document.scripts.length",
                "contextId":browser.context,"returnByValue":true
            })).unwrap();
            assert_eq!(parked["result"]["value"], true);
            // Replace fetch only in this disposable isolated world. No requests
            // are sent to Outlook even while exercising the production script.
            browser
                .call("Network.setBlockedURLs", json!({"urls":["*"]}))
                .unwrap();
            browser.call("Runtime.evaluate",json!({
                "expression":"globalThis.fetch = async () => new Response(null, {status:401})",
                "contextId":browser.context
            })).unwrap();
            assert_eq!(
                browser.fetch(Read::Startup, startup_status),
                Err(Error::StartupUnauthorized)
            );
            assert_eq!(browser.read(Read::Startup), Err(Error::Expired));
            assert_eq!(
                browser.read(Read::Thread(&"Ab".parse().unwrap(), None)),
                Err(Error::Http(401))
            );
            // The transport uses a fixed, same-origin path even when an
            // attachment identifier contains reserved URL characters.
            browser.call("Runtime.evaluate",json!({
                "expression":r#"globalThis.fetch = async (path, options) => {
                    if (path !== '/owa/service.svc/s/GetFileAttachment?id=A%2B%26B&isDownload=true'
                        || options.method !== 'GET' || options.redirect !== 'manual'
                        || options.mode !== 'same-origin' || options.body !== undefined) throw Error();
                    return new Response(new Uint8Array([0,255,1]), {
                        headers: {'Content-Disposition':'attachment'}
                    });
                }"#,
                "contextId":browser.context
            })).unwrap();
            let file_id = "A+&B".parse().unwrap();
            let file = browser
                .compose(wire::compose::Operation::Download(&file_id))
                .unwrap();
            assert_eq!(file["Content"], "AP8B");
            use crate::tests::{page, startup, thread};
            let mut settings = startup();
            settings["owaUserConfig"]["unrelated"] = json!("omit");
            settings["findFolders"]["Body"]["ResponseMessages"]["Items"][0]["RootFolder"]["Folders"]
                [2]["ParentFolderId"] = json!({"Id":"Root"});
            let counts = crate::tests::single(
                json!({"RootFolder":{"Folders":[{"FolderId":{"Id":"In"},"UnreadCount":9}]}}),
            );
            let mut protected = crate::tests::items();
            let item = &mut protected["Body"]["ResponseMessages"]["Items"][0]["Items"][0];
            item["IsEncrypted"] = json!(true);
            item["NormalizedBody"] = json!({"BodyType":"Text","Value":"withhold"});
            let replies = json!([
                ["GetItem", protected],
                [
                    "UpdateItem",
                    crate::tests::single(
                        json!({"__type":"UpdateItemResponseMessage:#Exchange","Items":[{"ItemId":{"Id":"three"}}]})
                    )
                ],
                ["StartupData", settings],
                ["StartupData", settings],
                ["FindConversation", page()],
                ["StartupData", settings],
                ["StartupData", settings],
                ["FindFolder", counts],
                ["StartupData", settings],
                ["GetConversationItems", thread()],
                ["GetItem", crate::tests::items()],
                ["StartupData", settings],
            ]);
            browser.call("Runtime.callFunctionOn",json!({
                "executionContextId":browser.context,
                "arguments":[{"value":replies}],
                "functionDeclaration":r#"function (replies) {
                    globalThis.fetch = async (path, options) => {
                        const [action, data] = replies.shift();
                        const expected = action === "StartupData"
                            ? "/owa/startupdata.ashx?app=Mail"
                            : "/owa/service.svc?action=" + action + "&app=Mail";
                        if (options.redirect !== 'manual' || options.mode !== 'same-origin'
                            || options.credentials !== 'same-origin' || options.method !== 'POST'
                            || options.cache !== 'no-store' || options.referrerPolicy !== 'no-referrer'
                            || options.headers.Action !== action || path !== expected) throw Error();
                        if (action === "UpdateItem") {
                            const body = JSON.parse(options.body).Body;
                            if (!body.SuppressReadReceipts || body.MessageDisposition !== "SaveOnly" ||
                                body.ItemChanges[0].Updates[0].Item.IsRead !== false) throw Error();
                        }
                        return new Response(JSON.stringify(data));
                    };
                }"#
            })).unwrap();
            let data = browser
                .read(Read::Items(&["three".parse().unwrap()]))
                .unwrap();
            let item = &data["Body"]["ResponseMessages"]["Items"][0]["Items"][0];
            assert_eq!(item["IsRightsManaged"], true);
            assert!(item["NormalizedBody"].is_null() && item["Preview"].is_null());
            let mark = crate::SetRead {
                scope: crate::ReadScope::Message("Ab".parse().unwrap(), "three".parse().unwrap()),
                read: false,
            };
            let reply = browser
                .write_read_state(&mark, &"In".parse().unwrap())
                .unwrap();
            mark.validate_result(&reply).unwrap();
            let data = browser.read(Read::Startup).unwrap();
            assert!(data["owaUserConfig"]["unrelated"].is_null());
            // Stay in the isolated synthetic document. Real startup would
            // navigate away and lose the mocked fetch implementation.
            let startup = wire::startup(&browser.read(Read::Startup).unwrap()).unwrap();
            let (mut service, inbox) = crate::Service::from_startup(browser, startup).unwrap();
            let folder = inbox.mail.active_folder().unwrap();
            assert_eq!(folder.rows().len(), 2);
            assert_eq!(service.folders().unwrap()[0].unread, Some(9));
            let messages = service
                .thread(
                    &folder.rows()[0].id,
                    &outlook_core::Thread::default(),
                    || true,
                )
                .unwrap();
            assert_eq!(messages.nodes[0].items.len(), 3);
            assert_eq!(messages.items.len(), 3);
            assert!(folder.rows()[0].unread.is_unread_in_folder());
            if launch == 1 {
                // Closing the reader must interrupt an outstanding browser call.
                let cancel = std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(100));
                    stop.store(true, std::sync::atomic::Ordering::Release);
                });
                let start = Instant::now();
                let pending = service.transport.call(
                    "Runtime.evaluate",
                    json!({
                        "expression":"new Promise(() => {})", "awaitPromise":true
                    }),
                );
                cancel.join().unwrap();
                assert_eq!(pending, Err(Error::Browser));
                assert!(start.elapsed() < Duration::from_secs(3));
                continue;
            }
            // An extra page must stop the session, even when it is blank.
            let pipe = &mut service.transport.pipe;
            let result = pipe.call(None, "Target.createTarget", json!({"url":"about:blank"}));
            assert!(result.is_err() || service.transport.alive().is_err());
        }
        Profile::at(&root).unwrap().remove().unwrap();
    }
}

#[cfg(test)]
#[path = "boot_test.rs"]
mod boot_test;
