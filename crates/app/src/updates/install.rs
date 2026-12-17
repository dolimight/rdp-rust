//! Every session holds a shared lease. The helper needs exclusive access before running setup.
use super::{Preferences, dir, feed};
use anyhow::{Context, Result, bail, ensure};
use std::sync::OnceLock;
use std::{
    fs::{self, File},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
static SESSION: OnceLock<File> = OnceLock::new();

pub fn installed() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join(crate::win::INSTALL_EXE_REL)
}

pub fn lock(name: &str) -> Result<File> {
    Ok(File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir().join(name))?)
}
pub fn join() -> Result<()> {
    let f = lock("instances")?;
    f.try_lock_shared()
        .context("An update is being installed. Try again shortly")?;
    let _ = SESSION.set(f);
    Ok(())
}
pub fn exclusive() -> Result<File> {
    let f = lock("instances")?;
    f.try_lock()
        .context("Close other RDP Rust windows and sessions to update")?;
    Ok(f)
}

pub fn launch(channel: &str) -> Result<()> {
    let _lease = exclusive()?;
    let (m, _file) = feed::verified(&dir(), channel)?;
    // Ask any running background tray agent to exit so Setup can overwrite the executable.
    super::background::stop_running();
    let helper = dir().join("rdp-rust-update.exe");
    fs::copy(std::env::current_exe()?, &helper)?;
    super::save("expected", m.version.as_bytes())?;
    if let Err(error) = Command::new(helper)
        .arg("--apply-staged-update")
        .current_dir(dir())
        .spawn()
    {
        let _ = fs::remove_file(dir().join("expected"));
        return Err(error.into());
    }
    Ok(())
}

fn apply(exe: &Path) -> Result<()> {
    super::background::stop_running();
    let leader = lock("launcher")?;
    let start = Instant::now();
    while leader.try_lock().is_err() {
        ensure!(
            start.elapsed() < Duration::from_secs(15),
            "Launcher is still open"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let _guard = exclusive()?;
    let prefs = Preferences::load();
    let (m, _file) = feed::verified(&dir(), prefs.channel())?;
    ensure!(
        fs::read_to_string(dir().join("expected"))? == m.version,
        "Restart request expired"
    );
    // Old clients predate the lease protocol. Never ask Setup to close or restart them.
    let start = Instant::now();
    while File::options().write(true).share_mode(0).open(exe).is_err() {
        if start.elapsed() > Duration::from_secs(5) {
            bail!("The application is still in use")
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let status = Command::new(dir().join("ready/setup.exe"))
        .current_dir(dir().join("ready"))
        .creation_flags(0x08000000)
        .args([
            "/VERYSILENT",
            "/NOCLOSEAPPLICATIONS",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
        ])
        .status()?;
    ensure!(status.success(), "Setup failed");
    Ok(())
}

pub fn run_helper() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("--apply-staged-update"))
    {
        return false;
    }
    if std::env::current_exe().ok().as_ref() != Some(&dir().join("rdp-rust-update.exe"))
        || !dir().join("expected").exists()
    {
        return true;
    }
    let exe = installed();
    if let Err(error) = apply(&exe) {
        tracing::warn!(%error,"Update deferred");
    }
    if Command::new(&exe)
        .current_dir(exe.parent().unwrap())
        .spawn()
        .is_err()
    {
        crate::dialog::show_error(
            None,
            "RDP Rust could not restart",
            "Reopen RDP Rust or repair the installation with the original installer",
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_never_takes_an_active_sessions_lease() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("instances");
        let file = || {
            File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .unwrap()
        };
        let session = file();
        let installer = file();
        session.try_lock_shared().unwrap();
        assert!(installer.try_lock().is_err());
        drop(session);
        installer.try_lock().unwrap();
        assert!(file().try_lock_shared().is_err());
    }
}
