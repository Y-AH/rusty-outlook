//! The sole path from an HTTP request to a mailbox is a bounded read queue.
//! Each enable or rotation gets an independent lifetime, including replay.
pub(crate) mod auth;
pub(crate) mod events;
mod server;

use serde_json::Value;
use std::{
    net::{Ipv4Addr, TcpListener},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread,
    time::Duration,
};
use tokio::sync::oneshot;
use zeroize::Zeroizing;

pub const ENDPOINT: &str = "http://127.0.0.1:43127/mcp";

pub struct Request {
    pub name: String,
    pub arguments: Value,
    pub backend: Backend,
    pub reply: oneshot::Sender<Result<Value, &'static str>>,
}

#[derive(Clone)]
pub struct Backend {
    requests: SyncSender<Request>,
    pub events: Arc<events::Events>,
    active: Arc<AtomicBool>,
}

impl Backend {
    pub fn alive(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    fn tools(&self) -> Value {
        crate::live::mcp::tools()
    }

    pub(crate) async fn call(&self, name: &str, arguments: Value) -> Result<Value, &'static str> {
        if !self.alive() {
            return Err("Mailbox disconnected");
        }
        let (reply, response) = oneshot::channel();
        self.requests
            .try_send(Request {
                name: name.to_owned(),
                arguments,
                backend: self.clone(),
                reply,
            })
            .map_err(|_| "Mailbox busy or disconnected")?;
        // File transfers have a 120-second transport timeout plus identity checks.
        let seconds = if name == "mail_download_attachment" {
            180
        } else {
            45
        };
        let result = tokio::time::timeout(Duration::from_secs(seconds), response)
            .await
            .map_err(|_| "Read timed out")?
            .map_err(|_| "Mailbox disconnected")?;
        if !self.alive() {
            return Err("Mailbox disconnected");
        }
        result
    }
}

#[derive(Clone)]
pub struct Hub {
    requests: SyncSender<Request>,
    current: Arc<Mutex<Option<Backend>>>,
}

impl Hub {
    pub fn new() -> (Self, Receiver<Request>) {
        let (requests, receiver) = sync_channel(16);
        (
            Self {
                requests,
                current: Arc::default(),
            },
            receiver,
        )
    }

    pub fn current(&self) -> Option<Backend> {
        self.current.lock().unwrap().clone()
    }

    #[cfg(test)]
    pub(crate) fn start(&self) -> Backend {
        self.start_with(events::Events::new())
    }

    fn start_with(&self, events: events::Events) -> Backend {
        let backend = Backend {
            requests: self.requests.clone(),
            events: Arc::new(events),
            active: Arc::new(AtomicBool::new(true)),
        };
        if let Some(previous) = self.current.lock().unwrap().replace(backend.clone()) {
            previous.active.store(false, Ordering::Release);
            previous.events.close();
        }
        backend
    }

    pub fn stop(&self) {
        if let Some(backend) = self.current.lock().unwrap().take() {
            backend.active.store(false, Ordering::Release);
            backend.events.close();
        }
    }
}

pub struct Listener {
    hub: Hub,
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
    pub token: Zeroizing<String>,
    pub events: Arc<events::Events>,
}

impl Listener {
    pub fn bind() -> Result<TcpListener, &'static str> {
        TcpListener::bind((Ipv4Addr::LOCALHOST, 43127))
            .map_err(|_| "Cannot listen on port 43127. Check for another app using it.")
    }

    pub fn launch(
        hub: Hub,
        listener: TcpListener,
        access: auth::Access,
    ) -> Result<Self, &'static str> {
        const ERROR: &str = "Unable to start the local MCP server";
        listener.set_nonblocking(true).map_err(|_| ERROR)?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| ERROR)?;
        let socket = {
            let _guard = rt.enter();
            tokio::net::TcpListener::from_std(listener).map_err(|_| ERROR)?
        };
        let (shutdown, stop) = oneshot::channel();
        let token = access.token;
        let backend = hub.start_with(access.events);
        let events = backend.events.clone();
        let credential = token.clone();
        let thread = thread::Builder::new()
            .name("mail-mcp".to_string())
            .spawn(move || {
                rt.block_on(server::serve(socket, credential, backend.clone(), stop));
                backend.active.store(false, Ordering::Release);
            })
            .map_err(|_| {
                hub.stop();
                ERROR
            })?;
        Ok(Self {
            hub,
            shutdown: Some(shutdown),
            thread: Some(thread),
            token,
            events,
        })
    }

    pub fn running(&self) -> bool {
        self.hub.current().is_some_and(|backend| backend.alive())
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.hub.stop();
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rotation_invalidates_in_flight_reads_and_replay() {
        let (hub, queue) = Hub::new();
        let old = hub.start();
        let task =
            tokio::spawn(async move { old.call("mail_status", serde_json::json!({})).await });
        tokio::task::yield_now().await;
        let request = queue.try_recv().unwrap();
        let fresh = hub.start();
        assert!(!request.backend.alive());
        assert!(!Arc::ptr_eq(&fresh.events, &request.backend.events));
        request.reply.send(Ok(Value::Null)).unwrap();
        assert!(task.await.unwrap().is_err());
        hub.stop();
        assert!(!fresh.alive());
        assert!(hub.current().is_none());
    }
}
