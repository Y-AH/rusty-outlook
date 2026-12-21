//! A private, NUL-delimited Chrome DevTools Protocol connection. No listener,
//! port discovery, external attachment or process-name based cleanup.
use crate::{Error, Result, profile::Profile};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, ErrorKind, Write},
    os::unix::net::UnixStream,
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub(super) struct Pipe {
    child: Child,
    socket: BufReader<UnixStream>,
    cancelled: Arc<AtomicBool>,
    serial: u64,
    page: Option<String>,
    profile: Profile,
}

impl Pipe {
    pub fn launch(profile: Profile, cancelled: Arc<AtomicBool>, headless: bool) -> Result<Self> {
        profile.check_launch(headless)?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(Error::Browser);
        }
        let binary = [
            "/usr/bin/google-chrome",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
        ]
        .into_iter()
        .find(|path| Path::new(path).is_file())
        .ok_or(Error::Browser)?;
        let (socket, child) = UnixStream::pair().map_err(|_| Error::Browser)?;
        socket
            .set_read_timeout(Some(Duration::from_millis(150)))
            .map_err(|_| Error::Browser)?;
        socket
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(|_| Error::Browser)?;
        // Map stdin/stdout onto Chromium's inherited descriptors before exec.
        // All variable arguments are passed verbatim, outside the shell program.
        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                r#"exec "$@" 3<&0 4>&1 </dev/null >/dev/null"#,
                "rusty-outlook",
                binary,
            ])
            .arg(format!(
                "--user-data-dir={}",
                profile.path.to_str().ok_or(Error::Profile)?
            ))
            .args([
                "--remote-debugging-pipe",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-sync",
                "--disable-gpu",
                "--disable-session-crashed-bubble",
            ])
            .stdin(Stdio::from(std::os::fd::OwnedFd::from(
                child.try_clone().map_err(|_| Error::Browser)?,
            )))
            .stdout(Stdio::from(std::os::fd::OwnedFd::from(child)))
            .stderr(Stdio::null());
        if headless {
            command.arg("--headless=new");
            // The installed-browser test has an empty disposable profile and
            // synthetic responses. Never prompt a desktop keyring or resolve
            // remote hosts there. Live launches retain Chromium's defaults.
            #[cfg(test)]
            command.args([
                "--password-store=basic",
                "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
            ]);
        }
        let child = command
            .arg("about:blank")
            .spawn()
            .map_err(|_| Error::Browser)?;
        Ok(Self {
            child,
            socket: BufReader::new(socket),
            cancelled,
            serial: 0,
            page: None,
            profile,
        })
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    pub fn watch_pages(&mut self, target: &str) -> Result<()> {
        self.page = Some(target.to_owned());
        self.call(
            None,
            "Target.setDiscoverTargets",
            json!({"discover":true,"filter":[{"type":"page"}]}),
        )?;
        Ok(())
    }

    pub fn send(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<u64> {
        self.serial += 1;
        let mut message = json!({"id":self.serial,"method":method,"params":params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let mut bytes = serde_json::to_vec(&message).map_err(|_| Error::Browser)?;
        bytes.push(0);
        self.socket
            .get_mut()
            .write_all(&bytes)
            .map_err(|_| Error::Browser)?;
        Ok(self.serial)
    }

    pub fn next(&mut self, deadline: Instant) -> Result<Value> {
        let mut bytes = Vec::new();
        loop {
            if self.cancelled.load(Ordering::Relaxed) {
                return Err(Error::Browser);
            }
            if Instant::now() >= deadline {
                // Never retry on a stream after consuming a partial frame.
                return Err(if bytes.is_empty() {
                    Error::Offline
                } else {
                    Error::Browser
                });
            }
            let buf = match self.socket.fill_buf() {
                Ok([]) => return Err(Error::Browser),
                Ok(buf) => buf,
                Err(e)
                    if matches!(
                        e.kind(),
                        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(_) => return Err(Error::Browser),
            };
            let end = buf.iter().position(|c| *c == 0);
            let used = end.unwrap_or(buf.len());
            if bytes.len() + used > 32 * 1024 * 1024 {
                return Err(Error::Browser);
            }
            bytes.extend_from_slice(&buf[..used]);
            self.socket.consume(used + usize::from(end.is_some()));
            if end.is_some() {
                let event: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Browser)?;
                if event["method"] == "Target.targetDestroyed"
                    && event["params"]["targetId"].as_str() == self.page.as_deref()
                {
                    return Err(Error::Browser);
                }
                if (event["method"] == "Target.targetCreated"
                    || (event["method"] == "Target.attachedToTarget"
                        && event["params"]["waitingForDebugger"] == true))
                    && event["params"]["targetInfo"]["type"] == "page"
                    && event["params"]["targetInfo"]["targetId"].as_str() != self.page.as_deref()
                {
                    return Err(Error::ExtraPage);
                }
                if matches!(
                    event["method"].as_str(),
                    Some("Target.detachedFromTarget" | "Inspector.targetCrashed")
                ) || (event["method"] == "Target.attachedToTarget"
                    && event["params"]["waitingForDebugger"] == true)
                {
                    return Err(Error::Browser);
                }
                return Ok(event);
            }
        }
    }

    pub fn call(&mut self, session: Option<&str>, method: &str, params: Value) -> Result<Value> {
        let id = self.send(session, method, params)?;
        self.reply(id, Instant::now() + Duration::from_secs(30))
    }

    fn reply(&mut self, id: u64, deadline: Instant) -> Result<Value> {
        loop {
            // A timed-out command may still have a response in flight. Do
            // not retry on this pipe as if the fetch itself had failed.
            let mut event = self.next(deadline).map_err(|e| match e {
                Error::Offline => Error::Browser,
                other => other,
            })?;
            // An unexpected reload must not hang behind an unanswered
            // Fetch pause, nor replace the parked document.
            if event["method"] == "Fetch.requestPaused" {
                return Err(Error::Expired);
            }
            if event["id"] == id {
                if event["error"].is_object() {
                    return Err(Error::Browser);
                }
                return Ok(event["result"].take());
            }
        }
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.send(None, "Browser.close", json!({}));
        for _ in 0..60 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_or_late_commands_are_terminal_and_release_the_profile() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("test");
        for frame in [
            "",  // timeout before the first byte
            "{", // timeout in a partial reply
            r#"{"method":"Target.targetDestroyed","params":{"targetId":"main"}}"#,
            r#"{"method":"Inspector.targetCrashed"}"#,
            "EOF",
        ] {
            let (socket, mut peer) = UnixStream::pair().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_millis(10)))
                .unwrap();
            let mut pipe = Pipe {
                child: Command::new("/usr/bin/true").spawn().unwrap(),
                socket: BufReader::new(socket),
                cancelled: Arc::new(AtomicBool::new(false)),
                serial: 0,
                page: Some("main".into()),
                profile: Profile::at(&root).unwrap(),
            };
            if frame == "EOF" {
                drop(peer);
            } else {
                peer.write_all(frame.as_bytes()).unwrap();
                if frame.ends_with('}') {
                    peer.write_all(b"\0").unwrap();
                }
            }
            assert!(Profile::at(&root).is_err());
            assert_eq!(
                pipe.reply(1, Instant::now() + Duration::from_millis(60)),
                Err(Error::Browser)
            );
            drop(pipe);
            Profile::at(&root).unwrap().ensure_idle().unwrap();
        }
    }
}
