//! The only caller of persistent storage. Never construct a browser in a demo.
use crate::demo;
use outlook_core::Mailbox;
use outlook_store::{Store, View};
use std::{env, path::PathBuf, time::SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scenario {
    Ready,
    Offline,
    Interrupted,
    Showcase,
    #[cfg(feature = "desktop")]
    Mcp,
    #[cfg(feature = "desktop")]
    Slow,
    #[cfg(feature = "desktop")]
    Network,
    #[cfg(feature = "desktop")]
    Expired,
    #[cfg(feature = "desktop")]
    Unauthorized,
    #[cfg(feature = "desktop")]
    Previews,
    #[cfg(feature = "desktop")]
    Guarded,
    #[cfg(feature = "desktop")]
    Denied,
    #[cfg(feature = "desktop")]
    Partial,
}

#[derive(Clone, Copy)]
pub struct Config {
    pub persistent: bool,
    pub second: bool,
    pub scenario: Scenario,
}

impl Config {
    pub fn parse(persistent: bool, name: &str) -> Option<Self> {
        let scenario = match name {
            "" | "switch" => Scenario::Ready,
            "offline" => Scenario::Offline,
            "interrupted" => Scenario::Interrupted,
            "showcase" if !persistent => Scenario::Showcase,
            #[cfg(feature = "desktop")]
            "mcp" if !persistent => Scenario::Mcp,
            #[cfg(feature = "desktop")]
            "slow" => Scenario::Slow,
            #[cfg(feature = "desktop")]
            "network" => Scenario::Network,
            #[cfg(feature = "desktop")]
            "expired" => Scenario::Expired,
            #[cfg(feature = "desktop")]
            "unauthorized" => Scenario::Unauthorized,
            #[cfg(feature = "desktop")]
            "previews" => Scenario::Previews,
            #[cfg(feature = "desktop")]
            "guarded" => Scenario::Guarded,
            #[cfg(feature = "desktop")]
            "denied" => Scenario::Denied,
            #[cfg(feature = "desktop")]
            "partial" => Scenario::Partial,
            _ => return None,
        };
        Some(Self {
            persistent,
            second: name == "switch",
            scenario,
        })
    }
    fn account(self) -> &'static str {
        if self.second { "demo-2" } else { "demo" }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Failure {
    Storage,
    Empty,
}

pub struct Provider {
    store: Option<Store>,
    // Exclude another writer or logical sign-out during a persistent demo.
    _lock: Option<std::fs::File>,
    pub config: Config,
}

fn path() -> Result<PathBuf, Failure> {
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/state"))
        })
        .ok_or(Failure::Storage)?;
    let dir = base.join("rusty-outlook-demo");
    std::fs::create_dir_all(&dir).map_err(|_| Failure::Storage)?;
    Ok(dir.join("synthetic.sqlite3"))
}

impl Provider {
    pub fn open(config: Config) -> Result<Self, Failure> {
        let (store, lock) = if config.persistent {
            let path = path()?;
            let lock = std::fs::File::open(path.parent().ok_or(Failure::Storage)?)
                .map_err(|_| Failure::Storage)?;
            lock.try_lock().map_err(|_| Failure::Storage)?;
            (
                Some(Store::open(&path).map_err(|_| Failure::Storage)?),
                Some(lock),
            )
        } else {
            (None, None)
        };
        Ok(Self {
            config,
            store,
            _lock: lock,
        })
    }

    pub fn start(&mut self) -> Result<Mailbox, Failure> {
        if let Some(db) = &mut self.store {
            if let Some(mail) = db
                .load(self.config.account(), "primary", View::All)
                .map_err(|_| Failure::Storage)?
            {
                return Ok(mail);
            }
            if matches!(
                self.config.scenario,
                Scenario::Offline | Scenario::Interrupted
            ) {
                return Err(Failure::Empty);
            }
        }
        let mut mail = self.fixture();
        mail.synced_at = Some(SystemTime::now());
        self.save(&mail)?;
        Ok(mail)
    }

    pub fn fixture(&self) -> Mailbox {
        let mut mail = demo::mailbox(self.config.second);
        if self.config.scenario == Scenario::Showcase && !self.config.second {
            demo::populate_showcase(&mut mail);
        }
        mail
    }

    pub fn save(&mut self, mail: &Mailbox) -> Result<(), Failure> {
        if mail.account().as_str() != self.config.account() || mail.id().as_str() != "primary" {
            return Err(Failure::Storage);
        }
        if let Some(db) = &mut self.store {
            db.save(mail, View::All).map_err(|_| Failure::Storage)?;
        }
        Ok(())
    }

    pub fn forget(&mut self) -> Result<(), Failure> {
        if let Some(db) = &mut self.store {
            db.forget(self.config.account(), "primary")
                .map_err(|_| Failure::Storage)?;
        }
        Ok(())
    }
}
