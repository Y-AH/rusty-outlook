use base64::prelude::*;
use serde_json::{Value, json};
use std::{
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};
use url::Url;

use crate::navigation::{
    Destination, START, boot_policy, callback, denied, destination, handoff, landing,
};
use crate::{Error, Read, Result, Startup, Transport, pipe::Pipe, profile::Profile, wire};

const LANDING: &str = "<!doctype html><meta charset=utf-8><title>Rusty Outlook</title><p>Rusty Outlook is checking this session. Keep this window open while using the native reader.</p>";
const INERT_POLICY: &str =
    "default-src 'none'; connect-src 'self'; base-uri 'none'; form-action 'none'";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Navigation {
    Resume,
    Interactive,
    Recheck,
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

fn startup_status(code: u64) -> Result<()> {
    match code {
        401 => Err(Error::StartupUnauthorized),
        440 => Err(Error::StartupExpired),
        0 | 301 | 302 | 303 | 307 | 308 => Err(Error::StartupRedirect),
        _ => status(code),
    }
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

    fn sign_in(&mut self, mode: Navigation) -> Result<Option<Startup>> {
        let interactive = mode != Navigation::Resume;
        let (start, synthetic) = match mode {
            Navigation::Resume => (START, false),
            Navigation::Interactive | Navigation::Recheck => {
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
            } else if mode == Navigation::Recheck {
                30
            } else {
                900
            });
        let mut bootstrap_origin = None;
        let mut local_landing = None;
        let mut startup = None;
        let mut parked = false;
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
                    let url = p["request"]["url"].as_str().ok_or(Error::Browser)?;
                    let doc = p["resourceType"] == "Document";
                    let main = p["frameId"] == main_frame;
                    let pending = p["responseStatusCode"].is_null();
                    if let Some(target) = &local_landing {
                        // Do not round-trip through START again. The only
                        // allowed navigation is fulfilled locally below.
                        if !pending
                            || !main
                            || !doc
                            || url != target
                            || p["request"]["method"] != "GET"
                        {
                            self.block(request)?;
                            continue;
                        }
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
                        let route = destination(url, doc, main, interactive)?;
                        if mode == Navigation::Recheck && main && route == Destination::Login {
                            return Err(Error::Expired);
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
                    } else if self.continue_outlook(p, url, interactive)? {
                        continue;
                    }
                    if !main || !doc || parked {
                        return Err(Error::Protocol);
                    }
                    self.document(request, INERT_POLICY, LANDING)?;
                    parked = true;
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
                    if parked && landing(&url) && local_landing.as_ref().is_none_or(|v| *v == url) {
                        break main_frame;
                    }
                    bootstrap_origin = if interactive && landing(&url) {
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

    // Return false only for a supported document to replace with LANDING.
    fn continue_outlook(&mut self, p: &Value, url: &str, interactive: bool) -> Result<bool> {
        let code = p["responseStatusCode"].as_u64().ok_or(Error::Protocol)?;
        let request = &p["requestId"];
        if matches!(code, 301 | 302 | 303 | 307 | 308) {
            self.pipe.send(
                Some(&self.session),
                "Fetch.continueRequest",
                json!({"requestId":request}),
            )?;
            return Ok(true);
        }
        status(code)?;
        if !(landing(url) || (interactive && callback(url))) {
            return Err(Error::OutlookDestination);
        }
        if interactive {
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
        }
        Ok(interactive)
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

    fn fetch(&mut self, read: Read<'_>, check: fn(u64) -> Result<()>) -> Result<Value> {
        let mut result = self.call(
            "Runtime.callFunctionOn",
            json!({
                "functionDeclaration":include_str!("read.js"),
                "executionContextId":self.context,
                "arguments":[{"value":read.request()}],"awaitPromise":true,"returnByValue":true,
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
    fn startup(&mut self) -> Result<Startup> {
        match self.fetch(Read::Startup, startup_status) {
            Err(Error::StartupUnauthorized | Error::StartupExpired | Error::StartupRedirect) => {
                self.sign_in(Navigation::Interactive)?
                    .ok_or(Error::StartupResponse)
            }
            result => wire::startup(&result?),
        }
    }

    fn recheck(&mut self) -> Result<Startup> {
        self.sign_in(Navigation::Recheck)?
            .ok_or(Error::StartupResponse)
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
            let data = browser
                .read(Read::Items(&["three".parse().unwrap()]))
                .unwrap();
            let item = &data["Body"]["ResponseMessages"]["Items"][0]["Items"][0];
            assert_eq!(item["IsRightsManaged"], true);
            assert!(item["NormalizedBody"].is_null() && item["Preview"].is_null());
            let data = browser.read(Read::Startup).unwrap();
            assert!(data["owaUserConfig"]["unrelated"].is_null());
            let (mut service, inbox) = crate::Service::connect(browser).unwrap();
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
