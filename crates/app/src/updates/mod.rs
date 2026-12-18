mod background;
mod feed;
mod install;
mod notify;
mod tray_menu;
use anyhow::Result;
pub use background::{ARG_CONNECT_PROFILE, ARG_OPEN_UPDATES, run as run_background};
pub use feed::VERSION;
pub use install::run_helper;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Write,
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

fn dir() -> PathBuf {
    let p = crate::win::local_directory().join("updates");
    let _ = fs::create_dir_all(&p);
    p
}

fn save(name: &str, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir())?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(dir().join(name))?;
    Ok(())
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Preferences {
    pub nightly: bool,
    pub automatic: bool,
    #[serde(default = "default_true")]
    pub background_updates: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            nightly: false,
            automatic: false,
            background_updates: true,
        }
    }
}
impl Preferences {
    pub(crate) fn load() -> Self {
        fs::read(dir().join("preferences.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Self {
                nightly: VERSION.contains("-nightly."),
                automatic: false,
                background_updates: true,
            })
    }
    pub fn channel(self) -> &'static str {
        if self.nightly { "nightly" } else { "stable" }
    }
}

pub fn register(session: bool) -> Result<Option<File>> {
    let is_installed = std::env::current_exe()? == install::installed();
    if !session && is_installed {
        background::ensure_running(Preferences::load());
    }
    if crate::win::IS_DEV || !is_installed {
        return Ok(None);
    }
    if !session {
        let leader = install::lock("launcher")?;
        if leader.try_lock().is_ok() {
            let guard = install::lock("instances")?;
            guard.try_lock_shared()?;
            return Ok(Some(leader));
        }
    }
    install::join()?;
    Ok(None)
}

enum Event {
    Available(Option<feed::Candidate>),
    Progress(u8),
    Ready(feed::Manifest),
    Failed(String),
}
pub struct Updates {
    pub visible: bool,
    pub prefs: Preferences,
    pub status: String,
    pub notes: String,
    pub ready: bool,
    pub available: Option<feed::Candidate>,
    pub progress: Option<u8>,
    pub leader: Option<File>,
    inbox: Option<Receiver<Event>>,
    next: Instant,
    failures: u32,
    failed_install: bool,
}
impl Updates {
    pub fn new(leader: Option<File>, open_updates: bool) -> Self {
        let mut s = Self {
            visible: open_updates,
            prefs: Preferences::default(),
            status: if crate::win::IS_DEV {
                "In-app updates are disabled in local dev builds".into()
            } else {
                "Updates are available in the installed app’s first launcher".into()
            },
            notes: String::new(),
            ready: false,
            available: None,
            progress: None,
            leader,
            inbox: None,
            next: if open_updates {
                Instant::now()
            } else {
                Instant::now() + Duration::from_secs(15)
            },
            failures: 0,
            failed_install: false,
        };
        if s.leader.is_none() {
            return s;
        }
        s.prefs = Preferences::load();
        s.status = "Waiting for the first check".into();
        let _ = fs::remove_file(dir().join("rdp-rust-update.exe"));
        let expected = dir().join("expected");
        if let Ok(version) = fs::read_to_string(&expected) {
            s.visible = true;
            if version == VERSION {
                s.status = format!("Updated to {VERSION}");
                let _ = fs::remove_dir_all(dir().join("ready"));
            } else {
                s.failed_install = true;
                s.status = "Update did not apply. Close other sessions and retry".into();
                s.next = Instant::now() + Duration::from_secs(86400);
            }
            let _ = fs::remove_file(expected);
        }
        if dir().join("ready").exists() {
            let (tx, rx) = mpsc::channel();
            let channel = s.prefs.channel();
            s.inbox = Some(rx);
            std::thread::spawn(move || {
                let event = match feed::verified(&dir(), channel) {
                    Ok((manifest, _)) => Event::Ready(manifest),
                    Err(_) => {
                        let _ = fs::remove_dir_all(dir().join("ready"));
                        Event::Failed(
                            "Discarded an invalid or outdated download. Check again".into(),
                        )
                    }
                };
                let _ = tx.send(event);
            });
        }
        s
    }
    pub fn busy(&self) -> bool {
        self.inbox.is_some()
    }
    pub fn configure(&mut self, prefs: Preferences) {
        if self.busy() || self.ready || self.leader.is_none() {
            return;
        }
        if save("preferences.json", &serde_json::to_vec(&prefs).unwrap()).is_err() {
            self.status = "Unable to save update settings".into();
            return;
        }
        let channel_changed = self.prefs.nightly != prefs.nightly;
        self.prefs = prefs;
        background::ensure_running(prefs);
        if channel_changed || self.available.is_none() {
            self.available = None;
            self.notes.clear();
            self.check();
        }
    }
    pub fn check(&mut self) {
        if self.busy() || self.ready || self.leader.is_none() {
            return;
        }
        self.status = "Checking GitHub…".into();
        self.available = None;
        self.notes.clear();
        let channel = self.prefs.channel();
        let (tx, rx) = mpsc::channel();
        self.inbox = Some(rx);
        std::thread::spawn(move || {
            let result = match feed::check(channel) {
                Ok(c) => Event::Available(c),
                Err(e) => Event::Failed(e.to_string()),
            };
            let _ = tx.send(result);
        });
    }

    pub fn download(&mut self) {
        if self.busy() {
            return;
        }
        let Some(c) = self.available.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.inbox = Some(rx);
        self.progress = Some(0);
        self.status = "Downloading update…".into();
        std::thread::spawn(move || {
            let mut last = 0;
            let result = feed::stage(&dir(), &c, |pct| {
                if pct != last {
                    last = pct;
                    let _ = tx.send(Event::Progress(pct));
                }
            });
            let _ = tx.send(match result {
                Ok(()) => Event::Ready(c.manifest),
                Err(e) => Event::Failed(e.to_string()),
            });
        });
    }

    pub fn tick(&mut self) -> bool {
        if self.leader.is_none() || self.ready {
            return false;
        }
        if self.inbox.is_none() {
            if Instant::now() < self.next {
                return false;
            }
            self.check();
            return true;
        }
        let mut changed = false;
        loop {
            let message = match self.inbox.as_ref().unwrap().try_recv() {
                Ok(m) => m,
                Err(mpsc::TryRecvError::Empty) => return changed,
                Err(_) => Event::Failed("Update interrupted. Try again".into()),
            };
            if let Event::Progress(p) = message {
                self.progress = Some(p);
                changed = true;
                continue;
            }
            self.inbox = None;
            self.progress = None;
            self.next = Instant::now() + Duration::from_secs(background::CHECK_INTERVAL_SECS);
            match message {
                Event::Ready(m) => {
                    self.ready = true;
                    self.available = None;
                    self.notes = m.notes;
                    if !self.failed_install {
                        self.status = format!("Version {} is ready to install", m.version);
                        let _ = notify::show_toast(
                            &format!("{} {} is ready to install", crate::win::APP_NAME, m.version),
                            "Click to open Updates and restart to finish installing.",
                            Some("Open Updates"),
                            None,
                        );
                    }
                }
                Event::Available(candidate) => {
                    self.failures = 0;
                    if let Some(c) = candidate {
                        self.status = format!("Version {} is available", c.manifest.version);
                        self.notes = c.manifest.notes.clone();
                        self.available = Some(c);
                        if self.prefs.automatic && install::exclusive().is_ok() {
                            self.download()
                        }
                    } else {
                        self.status = "You’re up to date on this channel".into()
                    }
                }
                Event::Failed(e) => {
                    self.failures = (self.failures + 1).min(4);
                    self.next = Instant::now() + Duration::from_secs(240 << self.failures);
                    self.status = e;
                }
                Event::Progress(_) => unreachable!(),
            }
            return true;
        }
    }

    pub fn restart(&mut self, dirty: bool) -> bool {
        if !self.ready || self.leader.is_none() {
            return false;
        }
        if dirty {
            self.status = "Save your connection settings before restarting".into();
            return false;
        }
        if let Err(e) = install::launch(self.prefs.channel()) {
            self.status = e.to_string();
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_default_enables_hourly_background_updates() {
        assert!(Preferences::default().background_updates);
        let legacy: Preferences =
            serde_json::from_str(r#"{"nightly":false,"automatic":true}"#).unwrap();
        assert!(legacy.background_updates);
        assert!(legacy.automatic);
    }
}
