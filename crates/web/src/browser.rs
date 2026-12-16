use base64::prelude::*;
use serde_json::{Value, json};
use std::{
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
use url::Url;

use crate::{Error, Read, Result, Transport, pipe::Pipe, profile::Profile};

const START: &str = "https://outlook.office.com/owa/";
// This extra policy is intersected with the site's own policy. The browser
// may run the sign-in bootstrap but cannot fetch mailbox data. Its attempted
// startup POST is intercepted at the request stage and never dispatched.
const BOOT_POLICY: &str = concat!(
    "default-src 'none'; base-uri 'self'; worker-src 'none'; ",
    "script-src 'unsafe-inline' https://res.public.onecdn.static.microsoft https://res.cdn.office.net; ",
    "style-src 'unsafe-inline' https://res.public.onecdn.static.microsoft; ",
    "frame-src https://login.microsoftonline.com https://login.live.com; ",
    "form-action https://login.microsoftonline.com https://login.live.com; ",
    "connect-src https://login.microsoftonline.com https://login.live.com ",
    "https://res.public.onecdn.static.microsoft https://res.cdn.office.net ",
    "https://outlook.office.com/owa/startupdata.ashx https://outlook.cloud.microsoft/owa/startupdata.ashx"
);
const LANDING: &str = "<!doctype html><meta charset=utf-8><title>Rusty Outlook</title><p>Rusty Outlook is checking this session. Keep this window open while using the native reader.</p>";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Navigation {
    Resume,
    Interactive,
    #[cfg(test)]
    Synthetic,
}

pub(super) struct Browser {
    pipe: Pipe,
    session: String,
    context: u64,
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

fn login_document(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        matches!(
            u.origin().ascii_serialization().as_str(),
            "https://login.microsoftonline.com" | "https://login.live.com"
        ) && u.username().is_empty()
            && u.password().is_none()
    })
}

fn denied(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        u.query_pairs()
            .chain(url::form_urlencoded::parse(
                u.fragment().unwrap_or_default().as_bytes(),
            ))
            .any(|(k, v)| k == "error" && v == "access_denied")
    })
}

fn callback(url: &str) -> bool {
    outlook_path(url, "/mail/oauthRedirect.html")
}

fn landing(url: &str) -> bool {
    ["/owa/", "/mail/", "/owa", "/mail", "/mail/inbox"]
        .iter()
        .any(|path| outlook_path(url, path))
}

fn outlook_path(url: &str, path: &str) -> bool {
    Url::parse(url).is_ok_and(|url| {
        matches!(
            url.origin().ascii_serialization().as_str(),
            "https://outlook.office.com" | "https://outlook.cloud.microsoft"
        ) && url.username().is_empty()
            && url.password().is_none()
            && url.path() == path
    })
}

impl Browser {
    pub fn open(cancelled: Arc<AtomicBool>) -> Result<Self> {
        let pipe = Pipe::launch(Profile::open()?, cancelled, false)?;
        let mut browser = Self::attach(pipe)?;
        browser.sign_in(Navigation::Resume)?;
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
            context: 0,
        })
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.pipe.call(Some(&self.session), method, params)
    }

    fn sign_in(&mut self, mode: Navigation) -> Result<()> {
        let mut interactive = mode == Navigation::Interactive;
        let synthetic = match mode {
            Navigation::Resume | Navigation::Interactive => false,
            #[cfg(test)]
            Navigation::Synthetic => true,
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
            .send(Some(&self.session), "Page.navigate", json!({"url":START}))?;
        let deadline = Instant::now() + Duration::from_secs(if synthetic { 10 } else { 900 });
        let mut parked = None;
        let frame = loop {
            let event = self.pipe.next(deadline)?;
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
                    if !synthetic && p["responseStatusCode"].is_null() {
                        let url = field(&p["request"], "url")?;
                        let doc = p["resourceType"] == "Document";
                        if denied(&url) {
                            return Err(Error::AccessDenied);
                        }
                        let login = login_document(&url);
                        if doc
                            && (login
                                || (p["frameId"] == main_frame && landing(&url))
                                || (interactive && callback(&url)))
                        {
                            self.pipe.send(
                                Some(&self.session),
                                "Fetch.continueRequest",
                                json!({"requestId":request,"interceptResponse":!login}),
                            )?;
                            continue;
                        }
                        self.pipe.send(
                            Some(&self.session),
                            "Fetch.failRequest",
                            json!({"requestId":request,"errorReason":"BlockedByClient"}),
                        )?;
                        if doc {
                            return Err(Error::Protocol);
                        }
                        if interactive && outlook_path(&url, "/owa/startupdata.ashx") {
                            interactive = false;
                            nav = self.pipe.send(
                                Some(&self.session),
                                "Page.navigate",
                                json!({"url":START}),
                            )?;
                        }
                        continue;
                    }
                    let code = if synthetic {
                        200
                    } else {
                        p["responseStatusCode"].as_u64().ok_or(Error::Protocol)?
                    };
                    if matches!(code, 301 | 302 | 303 | 307 | 308) {
                        self.pipe.send(
                            Some(&self.session),
                            "Fetch.continueRequest",
                            json!({"requestId":request}),
                        )?;
                        continue;
                    }
                    status(code)?;
                    let url = field(&p["request"], "url")?;
                    if !(landing(&url) || (interactive && callback(&url))) {
                        return Err(Error::Protocol);
                    }
                    if interactive {
                        let mut headers = p["responseHeaders"]
                            .as_array()
                            .ok_or(Error::Protocol)?
                            .clone();
                        headers.push(json!({"name":"Content-Security-Policy","value":BOOT_POLICY}));
                        self.pipe.send(
                            Some(&self.session),
                            "Fetch.continueResponse",
                            json!({
                                "requestId":request,"responseCode":200,"responseHeaders":headers
                            }),
                        )?;
                        continue;
                    }
                    if p["frameId"] != main_frame {
                        return Err(Error::Protocol);
                    }
                    parked = Some(field(p, "frameId")?);
                    let document = json!({
                        "requestId":request,"responseCode":200,
                        "responseHeaders":[
                            {"name":"Content-Type","value":"text/html; charset=utf-8"},
                            {"name":"Cache-Control","value":"no-store"},
                            {"name":"Content-Security-Policy","value":"default-src 'none'; connect-src 'self'; base-uri 'none'; form-action 'none'"}
                        ],"body":BASE64_STANDARD.encode(LANDING)
                    });
                    self.pipe
                        .send(Some(&self.session), "Fetch.fulfillRequest", document)?;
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
                    if let Some(id) = &parked
                        && frame["id"] == *id
                        && landing(&url)
                    {
                        break id.clone();
                    }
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
        Ok(())
    }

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
}

impl Transport for Browser {
    fn startup(&mut self) -> Result<Value> {
        match self.read(Read::Startup) {
            Err(Error::Expired) => {
                self.sign_in(Navigation::Interactive)?;
                self.read(Read::Startup)
            }
            result => result,
        }
    }

    fn read(&mut self, read: Read<'_>) -> Result<Value> {
        let mut result = self.call(
            "Runtime.callFunctionOn",
            json!({
                "functionDeclaration":include_str!("read.js"),
                "executionContextId":self.context,
                "arguments":[{"value":read.request()}],"awaitPromise":true,"returnByValue":true,
            }),
        )?;
        let reply = &mut result["result"]["value"];
        if reply["offline"] == true {
            return Err(Error::Offline);
        }
        status(reply["status"].as_u64().ok_or(Error::Protocol)?)?;
        if reply["data"].is_null() {
            return Err(Error::Protocol);
        }
        Ok(reply["data"].take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn denial_expiry_and_transient_errors_are_distinct() {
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
        for _ in 0..2 {
            let profile = Profile::at(&root).unwrap();
            let pipe = Pipe::launch(profile, Arc::new(AtomicBool::new(false)), true).unwrap();
            let mut browser = Browser::attach(pipe).unwrap();
            browser.sign_in(Navigation::Synthetic).unwrap();
            browser.alive().unwrap();
            // Replace fetch only in this disposable isolated world. No requests
            // are sent to Outlook even while exercising the production script.
            browser
                .call("Network.setBlockedURLs", json!({"urls":["*"]}))
                .unwrap();
            use crate::tests::{page, startup, thread};
            let mut settings = startup();
            settings["owaUserConfig"]["unrelated"] = json!("omit");
            settings["findFolders"]["Body"]["ResponseMessages"]["Items"][0]["RootFolder"]["Folders"]
                [2]["ParentFolderId"] = json!({"Id":"Root"});
            let counts = crate::tests::single(
                json!({"RootFolder":{"Folders":[{"FolderId":{"Id":"In"},"UnreadCount":9}]}}),
            );
            let replies = json!([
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
                        return new Response(JSON.stringify(data));
                    };
                }"#
            })).unwrap();
            let data = browser.read(Read::Startup).unwrap();
            assert!(data["owaUserConfig"]["unrelated"].is_null());
            let (mut service, inbox) = crate::Service::connect(browser).unwrap();
            let folder = inbox.mail.active_folder().unwrap();
            assert_eq!(folder.rows().len(), 2);
            assert_eq!(service.folders().unwrap()[0].unread, Some(9));
            let messages = service.thread(&folder.rows()[0].id, None, &[]).unwrap();
            assert_eq!(messages.nodes[0].items.len(), 3);
            assert_eq!(messages.items.len(), 3);
            assert!(folder.rows()[0].unread.is_unread_in_folder());
            // An extra page must stop the session, even when it is blank.
            let pipe = &mut service.transport.pipe;
            let result = pipe.call(None, "Target.createTarget", json!({"url":"about:blank"}));
            assert!(result.is_err() || service.transport.alive().is_err());
        }
        Profile::at(&root).unwrap().remove().unwrap();
    }
}
