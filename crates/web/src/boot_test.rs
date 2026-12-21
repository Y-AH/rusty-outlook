//! Chromium transport check against loopback only. No login or real mailbox.
use super::*;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;

#[test]
#[ignore = "requires installed Chrome or Chromium and loopback"]
fn browser_owns_the_request_but_never_receives_the_mail_in_script() {
    for headers in [
        json!({"Action":"StartupData","X-Message-Count":"17"}),
        crate::tests::boot_request()["headers"].take(),
    ] {
        exercise_startup(headers, 200, None);
    }
    for (status, error) in [
        (302, Error::StartupRedirect),
        (401, Error::StartupUnauthorized),
        (403, Error::AccessDenied),
    ] {
        exercise_startup(json!({"Action":"StartupData"}), status, Some(error));
    }
}

fn exercise_startup(headers: Value, status: u16, expected: Option<Error>) {
    let root = tempfile::tempdir().unwrap();
    let profile = Profile::at(&root.path().join("rusty-outlook")).unwrap();
    let pipe = Pipe::launch(profile, Arc::new(AtomicBool::new(false)), true).unwrap();
    let mut browser = Browser::attach(pipe).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let deadline = Instant::now() + Duration::from_secs(10);
    let server = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let mut conn = loop {
            if let Ok((socket, _)) = listener.accept() {
                break socket;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        };
        conn.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            let mut buf = [0; 1024];
            let n = conn.read(&mut buf).unwrap();
            assert!(n > 0 && bytes.len() < 16384);
            bytes.extend_from_slice(&buf[..n]);
        }
        assert!(bytes.starts_with(b"POST /owa/startupdata.ashx?app=Mail&n=7 HTTP/"));
        let body = crate::tests::bundled().to_string();
        let redirect = if status == 302 {
            "Location: /must-not-follow\r\n"
        } else {
            ""
        };
        write!(conn,
            "HTTP/1.1 {status} Test\r\n{redirect}Content-Type: application/x-javascript\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ).unwrap();
    });
    browser.call("Page.enable", json!({})).unwrap();
    browser
        .call("Fetch.enable", json!({"patterns":[{"urlPattern":"*"}]}))
        .unwrap();
    browser
        .pipe
        .send(
            Some(&browser.session),
            "Page.navigate",
            json!({"url":format!("{base}/mail/")}),
        )
        .unwrap();
    loop {
        let event = browser.pipe.next(deadline).unwrap();
        if event["method"] != "Fetch.requestPaused" {
            continue;
        }
        let p = &event["params"];
        let id = &p["requestId"];
        if p["resourceType"] == "Document" {
            let script = format!(
                r#"<script>
                window.result = fetch('/owa/startupdata.ashx?app=Mail&n=7', {{
                    method: 'POST', headers: {headers}
                }}).then(() => false, () => true);
            </script>"#
            );
            browser
                .document(
                    id,
                    "default-src 'none'; script-src 'unsafe-inline'; connect-src 'self'",
                    &script,
                )
                .unwrap();
        } else if matches!(p["resourceType"].as_str(), Some("Fetch" | "XHR")) {
            let mut synthetic = p["request"].clone();
            assert_eq!(
                synthetic["url"],
                format!("{base}/owa/startupdata.ashx?app=Mail&n=7")
            );
            synthetic["url"] = crate::tests::boot_request()["url"].take();
            Read::Startup.validate_bootstrap(&synthetic).unwrap();
            let captured = browser.receive_startup(id, p["frameId"].as_str().unwrap());
            if let Some(error) = expected {
                assert_eq!(captured.err(), Some(error));
            } else {
                let startup = captured.unwrap();
                assert_eq!(startup.bundled.unwrap().rows.len(), 2);
                assert_eq!(
                    startup.single_items[&"Ab".parse().unwrap()].as_str(),
                    "three"
                );
            }
            break;
        } else {
            browser.block(id).unwrap();
        }
    }
    server.join().unwrap();
    let rejected = browser
        .call(
            "Runtime.evaluate",
            json!({"expression":"window.result","awaitPromise":true,"returnByValue":true}),
        )
        .unwrap();
    assert_eq!(rejected["result"]["value"], true);
}

#[test]
#[ignore = "requires installed Chrome or Chromium and loopback"]
fn browser_keeps_persistent_site_state_across_clean_exit() {
    // A local site sets a disposable persistent cookie. The app never
    // imports any session state or supplies credentials to either child.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("test");
    for returning in [false, true] {
        let profile = Profile::at(&root).unwrap();
        let pipe = Pipe::launch(profile, Arc::default(), true).unwrap();
        let mut browser = Browser::attach(pipe).unwrap();
        // Use a new port so a previous speculative connection cannot
        // satisfy this visit. Persistent cookies are scoped to the host.
        let local = TcpListener::bind("127.0.0.1:0").unwrap();
        local.set_nonblocking(true).unwrap();
        let url = format!("http://{}/check", local.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut socket = loop {
                if let Ok((socket, _)) = local.accept() {
                    break socket;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            };
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut bytes = Vec::new();
            while !bytes.ends_with(b"\r\n\r\n") {
                let mut buf = [0; 1024];
                let n = socket.read(&mut buf).unwrap();
                assert!(n > 0 && bytes.len() < 16384);
                bytes.extend_from_slice(&buf[..n]);
            }
            let present = String::from_utf8(bytes)
                .unwrap()
                .lines()
                .any(|line| line.eq_ignore_ascii_case("Cookie: synthetic=present"));
            write!(socket,"HTTP/1.1 200 OK\r\nSet-Cookie: synthetic=present; Max-Age=3600; HttpOnly; SameSite=Lax\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").unwrap();
            present
        });
        browser.call("Page.enable", json!({})).unwrap();
        browser.call("Page.navigate", json!({"url":url})).unwrap();
        assert_eq!(server.join().unwrap(), returning);
        let deadline = Instant::now() + Duration::from_secs(5);
        while browser.pipe.next(deadline).unwrap()["method"] != "Page.loadEventFired" {}
        drop(browser);
    }
    Profile::at(&root).unwrap().ensure_idle().unwrap();
}
