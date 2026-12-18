//! Lightweight native Win32 background tray agent that checks for signed updates every 15 minutes
//! and displays a Windows notification when an update is available or ready to install.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs::File;
use std::os::windows::ffi::OsStrExt as _;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use windows::UI::Notifications::ToastNotification;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, KEY_SET_VALUE, REG_SZ, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegSetValueExW,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos,
    GetMessageW, HICON, KillTimer, LoadIconW, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetTimer, TranslateMessage, WINDOW_EX_STYLE, WM_APP, WM_CLOSE,
    WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{PCWSTR, w};

use super::notify;
use super::tray_menu::{MenuAction, MenuRow, TrayMenu};
use super::{Preferences, dir, feed, install};
use crate::paint::Glyph;
use crate::profiles::ProfileStore;
use crate::win;

pub const ARG_BACKGROUND: &str = "--background";
pub const ARG_OPEN_UPDATES: &str = "--open-updates";
pub const ARG_CONNECT_PROFILE: &str = "--connect-profile";

/// Background update check interval (15 minutes; ETag 304 responses do not count against GitHub
/// rate limits).
pub const CHECK_INTERVAL_SECS: u64 = 900;
const INITIAL_CHECK_DELAY_MS: u32 = 30_000;
const CHECK_INTERVAL_MS: u32 = (CHECK_INTERVAL_SECS * 1000) as u32;

const WM_TRAY: u32 = WM_APP + 10;
const WM_CHECK_DONE: u32 = WM_APP + 11;
const WM_MENU_ACTION: u32 = WM_APP + 12;
const WM_TOAST_ACTIVATED: u32 = WM_APP + 13;
const TIMER_CHECK: usize = 1;
const TRAY_ID: u32 = 1;
const MAX_TRAY_COMPUTERS: usize = 8;

/// Standard Windows `NIN_BALLOONUSERCLICK` notification code.
const NIN_BALLOONUSERCLICK: u32 = 1029;

const RUN_SUBKEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

fn window_class_name() -> PCWSTR {
    if win::IS_DEV {
        w!("RDPRustDevBackgroundAgent")
    } else {
        w!("RDPRustBackgroundAgent")
    }
}

fn run_value_name() -> PCWSTR {
    if win::IS_DEV {
        w!("RDP Rust Dev")
    } else {
        w!("RDP Rust")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CheckOutcome {
    Ready { version: String },
    Available { version: String },
    UpToDate,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum KnownUpdate {
    None,
    Available(String),
    Ready(String),
}

impl KnownUpdate {
    fn version(&self) -> Option<&str> {
        match self {
            Self::None => None,
            Self::Available(v) | Self::Ready(v) => Some(v.as_str()),
        }
    }

    fn is_ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }
}

/// Decides whether to show a Windows notification for `outcome`, deduplicating repeated
/// notifications for the same `(version, is_ready)` state unless the user triggered a manual
/// check. Transitioning from `Available` to `Ready` for the same version always notifies.
fn should_notify(
    outcome: &CheckOutcome,
    last_notified: &mut Option<(String, bool)>,
    manual: bool,
) -> Option<(String, String, bool)> {
    match outcome {
        CheckOutcome::Ready { version } => {
            if !manual
                && last_notified
                    .as_ref()
                    .is_some_and(|(v, ready)| v == version && *ready)
            {
                return None;
            }
            *last_notified = Some((version.clone(), true));
            Some((
                format!("{} {version} is ready to install", win::APP_NAME),
                "Click to open Updates and restart to finish installing.".into(),
                true,
            ))
        }
        CheckOutcome::Available { version } => {
            if !manual && last_notified.as_ref().is_some_and(|(v, _)| v == version) {
                return None;
            }
            *last_notified = Some((version.clone(), false));
            Some((
                format!("{} {version} is available", win::APP_NAME),
                "Click to open Updates and install the new version.".into(),
                true,
            ))
        }
        CheckOutcome::UpToDate if manual => Some((
            format!("{} is up to date", win::APP_NAME),
            format!("You are running version {}.", feed::VERSION),
            false,
        )),
        CheckOutcome::Failed(err) if manual => Some((
            format!("{} update check failed", win::APP_NAME),
            err.clone(),
            false,
        )),
        _ => None,
    }
}

/// Registers or removes the per-user Windows sign-in Run entry for the background update agent.
pub fn sync_autostart(enabled: bool) {
    if win::IS_DEV {
        return;
    }
    let exe = install::installed();
    if enabled && !exe.is_file() {
        return;
    }
    // SAFETY: standard per-user HKCU Run key update; handle is always closed.
    unsafe {
        let mut key = windows::Win32::System::Registry::HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            RUN_SUBKEY,
            Some(0),
            KEY_SET_VALUE,
            &mut key,
        )
        .is_err()
        {
            return;
        }
        if enabled {
            let cmd = format!("\"{}\" {ARG_BACKGROUND}", exe.display());
            let wide: Vec<u16> = OsStr::new(&cmd)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2);
            let _ = RegSetValueExW(key, run_value_name(), Some(0), REG_SZ, Some(bytes));
        } else {
            let _ = RegDeleteValueW(key, run_value_name());
        }
        let _ = RegCloseKey(key);
    }
}

/// Starts the background tray agent if enabled in preferences and not already running.
pub fn ensure_running(prefs: Preferences) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if exe != install::installed() {
        return;
    }
    if !win::IS_DEV {
        sync_autostart(prefs.background_updates);
        if !prefs.background_updates {
            stop_running();
            return;
        }
    }
    if is_running() {
        return;
    }
    let _ = Command::new(&exe)
        .arg(ARG_BACKGROUND)
        .current_dir(exe.parent().unwrap_or_else(|| Path::new(".")))
        .spawn();
}

/// Asks any running background tray agent to exit cleanly (e.g., before applying an update or when
/// the user disables background update checks).
pub fn stop_running() {
    // SAFETY: pure window lookup and asynchronous WM_CLOSE post.
    unsafe {
        if let Ok(hwnd) = FindWindowW(window_class_name(), PCWSTR::null())
            && !hwnd.is_invalid()
        {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

fn is_running() -> bool {
    // SAFETY: read-only window lookup.
    unsafe { FindWindowW(window_class_name(), PCWSTR::null()).is_ok_and(|hwnd| !hwnd.is_invalid()) }
}

/// Runs the background update tray process when invoked with `--background`.
/// Returns `true` if this process handled `--background` and should exit immediately afterward.
pub fn run() -> bool {
    if std::env::args_os().nth(1).as_deref() != Some(OsStr::new(ARG_BACKGROUND)) {
        return false;
    }
    if let Err(error) = run_loop() {
        tracing::warn!(%error, "Background update monitor stopped");
    }
    true
}

struct AgentState {
    window: HWND,
    icon: HICON,
    taskbar_created: u32,
    checking: Cell<bool>,
    manual_check: Cell<bool>,
    inbox: RefCell<Option<Receiver<CheckOutcome>>>,
    known: RefCell<KnownUpdate>,
    last_notified: RefCell<Option<(String, bool)>>,
    active_toasts: RefCell<Vec<ToastNotification>>,
    menu: Option<Box<TrayMenu>>,
    _lock: File,
}

impl AgentState {
    fn add_tray_icon(&self) {
        let mut nid = self.base_nid();
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = self.icon;
        write_wide_buf(&mut nid.szTip, &self.tooltip_text());
        // SAFETY: `nid.cbSize` is initialized and `self.window` is valid on this thread.
        unsafe {
            if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                tracing::warn!("Shell_NotifyIconW(NIM_ADD) failed");
            }
        }
    }

    fn update_tooltip(&self) {
        let mut nid = self.base_nid();
        nid.uFlags = NIF_TIP;
        write_wide_buf(&mut nid.szTip, &self.tooltip_text());
        // SAFETY: valid `NOTIFYICONDATAW` on the window's thread.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn show_notification(&self, title: &str, body: &str, open_updates: bool) {
        let hwnd = self.window.0 as isize;
        let on_activate = open_updates.then(|| -> Box<dyn Fn() + Send + Sync + 'static> {
            Box::new(move || {
                // SAFETY: posting to a closed window is a harmless no-op.
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd as _)),
                        WM_TOAST_ACTIVATED,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            })
        });
        let action_label = open_updates.then_some("Open Updates");
        match notify::show_toast(title, body, action_label, on_activate) {
            Ok(toast) => {
                let mut active = self.active_toasts.borrow_mut();
                if active.len() >= 4 {
                    active.remove(0);
                }
                active.push(toast);
                return;
            }
            Err(error) => {
                tracing::warn!(%error, "WinRT toast notification failed; falling back to tray balloon");
            }
        }
        let mut nid = self.base_nid();
        nid.uFlags = NIF_INFO | NIF_TIP;
        nid.dwInfoFlags = NIIF_INFO;
        write_wide_buf(&mut nid.szTip, &self.tooltip_text());
        write_wide_buf(&mut nid.szInfoTitle, title);
        write_wide_buf(&mut nid.szInfo, body);
        // SAFETY: valid `NOTIFYICONDATAW` on the window's thread.
        unsafe {
            if !Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
                tracing::warn!("Shell_NotifyIconW(NIM_MODIFY, NIF_INFO) fallback failed");
            }
        }
    }

    fn remove_tray_icon(&self) {
        let nid = self.base_nid();
        // SAFETY: removes the icon owned by this window.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    }

    fn base_nid(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: TRAY_ID,
            ..Default::default()
        }
    }

    fn tooltip_text(&self) -> String {
        if win::IS_DEV {
            return format!("{}: Click for quick-launch computers", win::APP_NAME);
        }
        match &*self.known.borrow() {
            KnownUpdate::Ready(v) => format!("{}: Update {v} ready to install", win::APP_NAME),
            KnownUpdate::Available(v) => format!("{}: Update {v} available", win::APP_NAME),
            KnownUpdate::None => format!("{}: Checking for updates every 15 min", win::APP_NAME),
        }
    }

    fn start_check(&self, manual: bool) {
        if self.checking.get() {
            return;
        }
        if win::IS_DEV {
            if manual {
                self.show_notification(
                    &format!("{} (Dev)", win::APP_NAME),
                    "Windows notifications are working. GitHub updates are disabled in local Dev builds.",
                    false,
                );
            }
            return;
        }
        let prefs = Preferences::load();
        if !manual && !prefs.background_updates {
            // User turned off background checks; exit cleanly.
            // SAFETY: closes our own window.
            unsafe {
                let _ = PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return;
        }
        self.checking.set(true);
        self.manual_check.set(manual);
        let (tx, rx) = mpsc::channel();
        *self.inbox.borrow_mut() = Some(rx);
        let hwnd = self.window.0 as isize;
        std::thread::spawn(move || {
            let outcome = perform_background_check(prefs);
            let _ = tx.send(outcome);
            // SAFETY: posting to a closed window is a harmless no-op.
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as _)), WM_CHECK_DONE, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn on_check_done(&self) {
        let outcome = self
            .inbox
            .borrow_mut()
            .take()
            .and_then(|rx| rx.try_recv().ok());
        self.checking.set(false);
        let manual = self.manual_check.replace(false);
        let Some(outcome) = outcome else {
            return;
        };
        match &outcome {
            CheckOutcome::Ready { version } => {
                *self.known.borrow_mut() = KnownUpdate::Ready(version.clone());
            }
            CheckOutcome::Available { version } => {
                *self.known.borrow_mut() = KnownUpdate::Available(version.clone());
            }
            CheckOutcome::UpToDate => {
                *self.known.borrow_mut() = KnownUpdate::None;
            }
            CheckOutcome::Failed(err) => {
                tracing::debug!(%err, "Hourly background update check failed");
            }
        }
        self.update_tooltip();
        let mut last = self.last_notified.borrow_mut();
        if let Some((title, body, open_updates)) = should_notify(&outcome, &mut last, manual) {
            drop(last);
            self.show_notification(&title, &body, open_updates);
        }
    }

    fn open_launcher(&self, open_updates: bool) {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let mut cmd = Command::new(&exe);
        if open_updates {
            cmd.arg(ARG_OPEN_UPDATES);
        }
        if let Some(parent) = exe.parent() {
            cmd.current_dir(parent);
        }
        let _ = cmd.spawn();
    }

    fn connect_profile(&self, profile_id: &str) {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let mut cmd = Command::new(&exe);
        cmd.arg(ARG_CONNECT_PROFILE).arg(profile_id);
        if let Some(parent) = exe.parent() {
            cmd.current_dir(parent);
        }
        let _ = cmd.spawn();
    }

    fn toggle_menu(&self) {
        let Some(menu) = self.menu.as_deref() else {
            self.open_launcher(false);
            return;
        };
        if menu.is_visible() {
            menu.hide();
            return;
        }
        if menu.was_just_hidden(Duration::from_millis(250)) {
            return;
        }
        let mut pt = POINT::default();
        // SAFETY: queries current cursor coordinates.
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        let rows = self.build_menu_rows();
        menu.show(pt, rows);
    }

    fn build_menu_rows(&self) -> Vec<MenuRow> {
        let badge = if win::IS_DEV {
            "Dev".to_owned()
        } else {
            format!(
                "v{}",
                feed::VERSION.split('-').next().unwrap_or(feed::VERSION)
            )
        };
        let mut rows = vec![
            MenuRow::Header {
                title: win::APP_NAME.to_owned(),
                badge,
            },
            MenuRow::Divider,
        ];

        let profiles = ProfileStore::open_default().list();
        if !profiles.is_empty() {
            rows.push(MenuRow::Section("COMPUTERS".into()));
            for profile in profiles.into_iter().take(MAX_TRAY_COMPUTERS) {
                let subtitle = if profile.group.trim().is_empty() {
                    profile.address.clone()
                } else {
                    format!("{} - {}", profile.group, profile.address)
                };
                rows.push(MenuRow::Item {
                    glyph: if profile.pinned {
                        Glyph::Pin
                    } else {
                        Glyph::Computer
                    },
                    accent_glyph: profile.pinned,
                    label: profile.name,
                    subtitle: Some(subtitle),
                    danger: false,
                    action: MenuAction::ConnectProfile(profile.id),
                });
            }
            rows.push(MenuRow::Divider);
        }

        rows.push(MenuRow::Item {
            glyph: Glyph::OpenInNew,
            accent_glyph: false,
            label: format!("Open {}", win::APP_NAME),
            subtitle: None,
            danger: false,
            action: MenuAction::OpenLauncher,
        });

        if let Some(version) = self.known.borrow().version() {
            let verb = if self.known.borrow().is_ready() {
                "Install update"
            } else {
                "Update available:"
            };
            rows.push(MenuRow::Item {
                glyph: Glyph::Download,
                accent_glyph: true,
                label: format!("{verb} v{version}"),
                subtitle: None,
                danger: false,
                action: MenuAction::OpenUpdates,
            });
        }

        rows.push(MenuRow::Item {
            glyph: Glyph::Refresh,
            accent_glyph: false,
            label: "Check for updates now".into(),
            subtitle: None,
            danger: false,
            action: MenuAction::CheckUpdates,
        });
        rows.push(MenuRow::Divider);
        rows.push(MenuRow::Item {
            glyph: Glyph::Power,
            accent_glyph: false,
            label: "Quit background monitor".into(),
            subtitle: None,
            danger: true,
            action: MenuAction::Quit,
        });
        rows
    }

    fn on_menu_action(&self) {
        let Some(action) = self.menu.as_deref().and_then(TrayMenu::take_action) else {
            return;
        };
        match action {
            MenuAction::OpenLauncher => self.open_launcher(false),
            MenuAction::OpenUpdates => self.open_launcher(true),
            MenuAction::CheckUpdates => self.start_check(true),
            MenuAction::ConnectProfile(id) => self.connect_profile(&id),
            MenuAction::Quit => {
                // SAFETY: closes our own window to exit the message loop cleanly.
                unsafe {
                    let _ = PostMessageW(Some(self.window), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

fn perform_background_check(prefs: Preferences) -> CheckOutcome {
    let channel = prefs.channel();
    if dir().join("ready").exists() {
        match feed::verified(&dir(), channel) {
            Ok((manifest, _)) => {
                return CheckOutcome::Ready {
                    version: manifest.version,
                };
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(dir().join("ready"));
            }
        }
    }
    match feed::check(channel) {
        Ok(Some(candidate)) => {
            if prefs.automatic && install::exclusive().is_ok() {
                if feed::stage(&dir(), &candidate, |_| {}).is_ok() {
                    return CheckOutcome::Ready {
                        version: candidate.manifest.version,
                    };
                }
            }
            CheckOutcome::Available {
                version: candidate.manifest.version,
            }
        }
        Ok(None) => CheckOutcome::UpToDate,
        Err(error) => CheckOutcome::Failed(error.to_string()),
    }
}

fn run_loop() -> anyhow::Result<()> {
    let lock = install::lock("background")?;
    if lock.try_lock().is_err() {
        // Another background agent instance is already running.
        return Ok(());
    }

    notify::ensure_registered();

    let instance = win::instance();
    let class_name = window_class_name();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(tray_wnd_proc),
        hInstance: instance.into(),
        lpszClassName: class_name,
        ..Default::default()
    };
    // SAFETY: registers a unique window class for this process.
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    // SAFETY: hidden top-level window (receives TaskbarCreated broadcasts).
    let window = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            run_value_name(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?
    };
    // SAFETY: loads the primary application icon (resource ID 1).
    let icon = unsafe { LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default() };
    // SAFETY: registers the Explorer taskbar restart notification message.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };

    let menu = TrayMenu::new(window, WM_MENU_ACTION).ok();
    let state = Box::new(AgentState {
        window,
        icon,
        taskbar_created,
        checking: Cell::new(false),
        manual_check: Cell::new(false),
        inbox: RefCell::new(None),
        known: RefCell::new(KnownUpdate::None),
        last_notified: RefCell::new(None),
        active_toasts: RefCell::new(Vec::new()),
        menu,
        _lock: lock,
    });
    win::attach(window, &*state);
    state.add_tray_icon();

    // Wait briefly after startup/sign-in before the first check, then switch to hourly.
    // SAFETY: valid window handle on this thread.
    unsafe {
        let _ = SetTimer(Some(window), TIMER_CHECK, INITIAL_CHECK_DELAY_MS, None);
    }

    // SAFETY: standard Win32 message loop for the hidden tray window.
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = KillTimer(Some(window), TIMER_CHECK);
        state.remove_tray_icon();
        win::detach(window);
        let _ = DestroyWindow(window);
    }
    let _ = Duration::from_secs(CHECK_INTERVAL_SECS);
    Ok(())
}

extern "system" fn tray_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: `AgentState` is attached before entering the message loop and detached after it exits.
    if let Some(state) = unsafe { win::attached::<AgentState>(hwnd) } {
        if msg == state.taskbar_created && state.taskbar_created != 0 {
            state.add_tray_icon();
            return LRESULT(0);
        }
        match msg {
            WM_TIMER if wparam.0 == TIMER_CHECK => {
                // Switch from initial 30s delay to the 1-hour recurring interval.
                // SAFETY: resets the timer owned by this window.
                unsafe {
                    let _ = SetTimer(Some(hwnd), TIMER_CHECK, CHECK_INTERVAL_MS, None);
                }
                state.start_check(false);
                return LRESULT(0);
            }
            WM_CHECK_DONE => {
                state.on_check_done();
                return LRESULT(0);
            }
            WM_TRAY => {
                let event = (lparam.0 as u32) & 0xFFFF;
                match event {
                    WM_LBUTTONUP | WM_RBUTTONUP => {
                        state.toggle_menu();
                    }
                    WM_LBUTTONDBLCLK => {
                        if let Some(menu) = state.menu.as_deref() {
                            menu.hide();
                        }
                        let open_updates = state.known.borrow().version().is_some();
                        state.open_launcher(open_updates);
                    }
                    NIN_BALLOONUSERCLICK => {
                        state.open_launcher(true);
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_MENU_ACTION => {
                state.on_menu_action();
                return LRESULT(0);
            }
            WM_TOAST_ACTIVATED => {
                state.open_launcher(true);
                return LRESULT(0);
            }
            WM_CLOSE => {
                // SAFETY: exits the GetMessageW loop so cleanup runs deterministically.
                unsafe { PostQuitMessage(0) };
                return LRESULT(0);
            }
            WM_DESTROY => {
                // SAFETY: ensures message loop terminates if destroyed externally.
                unsafe { PostQuitMessage(0) };
                return LRESULT(0);
            }
            _ => {}
        }
    }
    // SAFETY: default handling for all other messages.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn write_wide_buf<const N: usize>(dst: &mut [u16; N], text: &str) {
    dst.fill(0);
    let max = N.saturating_sub(1);
    for (slot, unit) in dst.iter_mut().take(max).zip(text.encode_utf16()) {
        *slot = unit;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_every_15_minutes() {
        assert_eq!(CHECK_INTERVAL_SECS, 900);
        assert_eq!(CHECK_INTERVAL_MS, 900_000);
    }

    #[test]
    fn deduplicates_notifications_per_version_unless_manual_or_promoted_to_ready() {
        let mut last = None;
        let avail = CheckOutcome::Available {
            version: "0.3.0".into(),
        };
        assert!(should_notify(&avail, &mut last, false).is_some());
        assert_eq!(last, Some(("0.3.0".into(), false)));
        // Same Available version on next check stays quiet.
        assert!(should_notify(&avail, &mut last, false).is_none());
        // Transitioning the same version from Available to Ready notifies!
        let ready_same = CheckOutcome::Ready {
            version: "0.3.0".into(),
        };
        assert!(should_notify(&ready_same, &mut last, false).is_some());
        assert_eq!(last, Some(("0.3.0".into(), true)));
        // Same Ready version stays quiet on subsequent automatic checks.
        assert!(should_notify(&ready_same, &mut last, false).is_none());
        // Manual check still notifies.
        assert!(should_notify(&avail, &mut last, true).is_some());
        // Newer version notifies again.
        let newer = CheckOutcome::Ready {
            version: "0.3.1".into(),
        };
        assert!(should_notify(&newer, &mut last, false).is_some());
        assert_eq!(last, Some(("0.3.1".into(), true)));
        // Up-to-date only notifies on manual check.
        assert!(should_notify(&CheckOutcome::UpToDate, &mut last, false).is_none());
        assert!(should_notify(&CheckOutcome::UpToDate, &mut last, true).is_some());
    }

    #[test]
    fn wide_buffer_always_null_terminates() {
        let mut buf = [0u16; 6];
        write_wide_buf(&mut buf, "abcdefghij");
        assert_eq!(buf[5], 0);
        assert_eq!(String::from_utf16_lossy(&buf[..5]), "abcde");
    }
}
