//! The window of one remote session, from connecting to the end.
//!
//! Everything here runs on the window's thread. Windows calls the window procedure again from inside
//! many functions (resizing, dialogs, messages from other threads), so the state sits in cells that
//! are borrowed only for single steps and never across such a call.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use ironrdp_client::rdp::{AutoReconnectDecision, RdpInputEvent, RdpOutputEvent};
use ironrdp_pdu::input::fast_path::FastPathInputEvent;
use ironrdp_rdpei::RdpeiInputState;
use rdp_rust_core::address::Address;
use rdp_rust_core::settings::{Gateway, Settings};
use rdp_rust_core::trust::{TrustStore, Verdict, fingerprint};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, HBRUSH, ScreenToClient, ValidateRect};
use windows::Win32::System::Threading::INFINITE;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::Ime::{
    CFS_POINT, COMPOSITIONFORM, GCS_RESULTSTR, HIMC, ImmAssociateContext, ImmGetCompositionStringW,
    ImmGetContext, ImmReleaseContext, ImmSetCompositionWindow,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetFocus, GetKeyState, MAPVK_VK_TO_VSC_EX, MapVirtualKeyW, ReleaseCapture,
    SetCapture, VK_CAPITAL, VK_NUMLOCK, VK_PACKET, VK_SCROLL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DefWindowProcW, DestroyCursor, DestroyWindow, DispatchMessageW, GWL_STYLE,
    GetClientRect, GetSystemMenu, GetWindowLongPtrW, GetWindowPlacement, HCURSOR, HHOOK, HTCLIENT,
    HWND_TOP, IDC_ARROW, InsertMenuW, IsIconic, IsZoomed, KBDLLHOOKSTRUCT, KillTimer,
    LLKHF_EXTENDED, LLKHF_UP, LoadCursorW, LoadIconW, MF_BYPOSITION, MF_SEPARATOR, MF_STRING, MSG,
    MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostMessageW,
    QS_ALLINPUT, SW_MINIMIZE, SW_SHOWNORMAL, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetCursor, SetCursorPos, SetTimer,
    SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, SetWindowsHookExW, ShowWindow,
    TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WINDOWPLACEMENT, WM_APP, WM_CHAR,
    WM_CLOSE, WM_COMMAND, WM_DPICHANGED, WM_ENTERMENULOOP, WM_ENTERSIZEMOVE, WM_ERASEBKGND,
    WM_EXITMENULOOP, WM_EXITSIZEMOVE, WM_IME_COMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NULL, WM_PAINT, WM_POINTERCAPTURECHANGED, WM_POINTERDOWN, WM_POINTERUP,
    WM_POINTERUPDATE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS, WM_SETTINGCHANGE,
    WM_SIZE, WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WM_XBUTTONDOWN, WM_XBUTTONUP,
    WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_VISIBLE,
};
use windows::core::w;

use crate::bar::{Bar, Command};
use crate::credentials::{self, Kind, Login, Question};
use crate::cursor;
use crate::dialog::{self, Answer, Icon, Prompt};
use crate::engine::{self, Display, Engine, Start};
use crate::input::{
    Button, Key, KeyAction, Keyboard, Mouse, ctrl_alt_delete, toggle_keys, type_text, unicode,
};
use crate::monitors;
use crate::paint::Painter;
use crate::panel::Panel;
use crate::pointer::{self, PointerTracker};
use crate::render::{Renderer, is_device_lost};
use crate::screenshot;
use crate::titlebar;
use crate::view::View;
use crate::win::{self, Class, attached, instance, monitor_rects, scale};

/// The engine has events.
const WM_WAKE: u32 = WM_APP;
/// The check for a direct route ended. `WPARAM` is its result, `LPARAM` the attempt it belongs to.
const WM_ROUTE: u32 = WM_APP + 1;
/// Asks about a certificate. `LPARAM` points to a [`CertificateQuestion`].
const WM_CERTIFICATE: u32 = WM_APP + 2;
const WM_BAR: u32 = WM_APP + 3;
/// Wake-on-LAN wait completed. `LPARAM` is the attempt it belongs to.
const WM_WOL: u32 = WM_APP + 4;

const TIMER_RESIZE: usize = 1;
/// Draws while Windows runs its own message loop, such as during a resize.
const TIMER_MODAL: usize = 2;
const TIMER_RESTORE: usize = 3;
const TIMER_NETWORK: usize = 4;

const MENU_FULL_SCREEN: usize = 0x10;
const MENU_CTRL_ALT_DEL: usize = 0x20;
const MENU_TYPE_CLIPBOARD: usize = 0x28;
const MENU_SCREENSHOT: usize = 0x30;
const MENU_SMART_SIZING: usize = 0x40;
const MENU_RECONNECT: usize = 0x50;

/// Waiting this long after the last size change keeps a drag from reconfiguring the remote desktop
/// on every step.
const RESIZE_DELAY_MS: u32 = 150;
/// Limit redundant small TCP writes. Clicks, wheel events and keys always flush immediately.
const MOVE_INTERVAL: Duration = Duration::from_millis(4);

/// Environment variable passed by the launcher when starting a saved profile session so the
/// session can capture a fresh thumbnail preview on disconnect.
pub const PROFILE_ID_ENV: &str = "RDP_RUST_PROFILE_ID";
/// Optional MAC address passed by the launcher/tray to send a Wake-on-LAN magic packet before
/// connecting.
pub const WOL_MAC_ENV: &str = "RDP_RUST_WOL_MAC";

pub struct Options {
    pub settings: Settings,
    /// Keep nothing on this computer.
    pub public: bool,
    /// Optional saved profile ID for thumbnail capture (falls back to `PROFILE_ID_ENV`).
    pub profile_id: Option<String>,
    /// Optional Wake-on-LAN MAC address (falls back to `WOL_MAC_ENV`).
    pub wol_mac: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Finding a route, asking for logins, or connecting.
    Connecting,
    Connected,
    Reconnecting,
    Ended,
}

struct CertificateQuestion<'a> {
    endpoint: &'a str,
    fingerprint: &'a str,
    problem: &'a str,
}

/// A login that worked or is about to be tried.
struct Known {
    login: Login,
    /// Save it once it has worked.
    save: bool,
}

struct Session {
    window: HWND,
    options: Options,
    target: Address,
    gateway: Option<Address>,
    through_gateway: Cell<bool>,
    attempt: Cell<isize>,
    phase: Cell<Phase>,
    finished: Cell<bool>,

    engine: RefCell<Option<Engine>>,
    wol_cancel: RefCell<Option<Arc<AtomicBool>>>,
    computer_login: RefCell<Option<Known>>,
    gateway_login: RefCell<Option<Known>>,
    trust: RefCell<TrustStore>,
    /// Certificates accepted until the window closes.
    trusted_once: RefCell<Vec<(String, String)>>,
    certificate_refused: Cell<bool>,
    /// The user accepted a certificate during this attempt, which can take longer than servers wait.
    certificate_asked: Cell<bool>,

    renderer: RefCell<Option<Renderer>>,
    dirty: Cell<bool>,
    frame_ready: Cell<bool>,
    modal: Cell<bool>,

    /// What the remote desktop was last told.
    display: Cell<Display>,
    smart_sizing: Cell<bool>,
    sent_multimon: Cell<bool>,
    local_scale: Cell<bool>,
    retry_fullscreen: Cell<bool>,
    sampled_at: Cell<Instant>,
    rdp_latency: Cell<Option<(Instant, u32)>>,
    full_screen: Cell<bool>,
    placement: Cell<WINDOWPLACEMENT>,

    keyboard: RefCell<Keyboard>,
    mouse: RefCell<Mouse>,
    rdpei_state: Cell<RdpeiInputState>,
    pointer_tracker: RefCell<PointerTracker>,
    text_input_open: Cell<bool>,
    pending_move: Cell<Option<(u16, u16)>>,
    last_move: Cell<Option<Instant>>,
    hook: Cell<HHOOK>,
    cursor: Cell<HCURSOR>,
    own_cursor: Cell<Option<HCURSOR>>,

    panel: Box<Panel>,
    bar: Box<Bar>,
}

thread_local! {
    /// The window whose session gets the keys from the keyboard hook.
    static HOOKED: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
}

/// Shows the session and returns when its window closes.
pub fn run(options: Options) -> anyhow::Result<()> {
    let target = options
        .settings
        .target()
        .ok_or_else(|| anyhow::anyhow!("The settings name no computer."))?;
    let title = match options.settings.target() {
        Some(address) if address.port == Some(3389) => address.host,
        _ => target.to_string(),
    };
    // SAFETY: loads this program's icon and a system cursor.
    let (icon, arrow) = unsafe {
        (
            LoadIconW(Some(instance()), windows::core::PCWSTR(1 as _))?,
            LoadCursorW(None, IDC_ARROW)?,
        )
    };
    let window = win::create_window(Class {
        name: w!("rdp-rust.session"),
        procedure,
        icon,
        cursor: HCURSOR::default(),
        background: HBRUSH::default(),
        title: &format!("{title} - {}", win::APP_NAME),
        style: WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        ex_style: Default::default(),
        parent: None,
    })?;
    win::set_taskbar_icon(window);
    titlebar::apply_theme(window);
    let trust = TrustStore::load(win::data_directory().join("known_hosts")).map_err(|error| {
        anyhow::anyhow!("The list of accepted certificates cannot be read: {error}")
    })?;
    let settings = &options.settings;
    let painter = Rc::new(Painter::new()?);
    let session = Box::new(Session {
        window,
        target,
        gateway: settings
            .gateway_address()
            .filter(|_| settings.gateway() != Gateway::Never),
        through_gateway: Cell::new(false),
        attempt: Cell::new(0),
        phase: Cell::new(Phase::Connecting),
        finished: Cell::new(false),
        engine: RefCell::default(),
        wol_cancel: RefCell::default(),
        computer_login: RefCell::default(),
        gateway_login: RefCell::default(),
        trust: RefCell::new(trust),
        trusted_once: RefCell::default(),
        certificate_refused: Cell::new(false),
        certificate_asked: Cell::new(false),
        renderer: RefCell::default(),
        dirty: Cell::new(true),
        frame_ready: Cell::new(false),
        modal: Cell::new(false),
        display: Cell::new(Display::new(1024, 768, 96)),
        smart_sizing: Cell::new(settings.flag("smart sizing")),
        sent_multimon: Cell::new(false),
        local_scale: Cell::new(false),
        retry_fullscreen: Cell::new(false),
        sampled_at: Cell::new(Instant::now()),
        rdp_latency: Cell::new(None),
        full_screen: Cell::new(false),
        placement: Cell::default(),
        keyboard: RefCell::default(),
        mouse: RefCell::default(),
        rdpei_state: Cell::default(),
        pointer_tracker: RefCell::default(),
        text_input_open: Cell::new(false),
        pending_move: Cell::new(None),
        last_move: Cell::new(None),
        hook: Cell::default(),
        cursor: Cell::new(arrow),
        own_cursor: Cell::new(None),
        panel: Panel::new(window, painter.clone())?,
        bar: Bar::new(
            window,
            WM_BAR,
            painter.clone(),
            &title,
            settings.flag("pinconnectionbar"),
        )?,
        options,
    });
    win::attach(window, &*session);
    let result = session.run();
    session.save_profile_thumbnail();
    session.unhook();
    let engine = session.engine.take();
    // SAFETY: the window belongs to this thread; the state is detached before it goes away.
    unsafe {
        let _ = ShowWindow(window, windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
        drop(engine);
        win::detach(window);
        drop(session);
        let _ = DestroyWindow(window);
    }
    result
}

impl Session {
    fn run(&self) -> anyhow::Result<()> {
        self.place_window()?;
        *self.renderer.borrow_mut() = Some(Renderer::new(self.window, self.client_size())?);
        self.connect();
        // SAFETY: an ordinary message loop on the thread that owns the windows.
        unsafe {
            loop {
                let mut message = MSG::default();
                // Present and flush pointer motion even under continuous window traffic.
                for _ in 0..64 {
                    if !PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                        break;
                    }
                    if self.panel.handle_message(&message) {
                        continue;
                    }
                    // Only text that programs type as characters needs translating.
                    if message.message == WM_KEYDOWN && message.wParam.0 == usize::from(VK_PACKET.0)
                    {
                        let _ = TranslateMessage(&message);
                    }
                    DispatchMessageW(&message);
                    if self.finished.get() {
                        return Ok(());
                    }
                }
                let wait = self.send_pending_input();
                self.draw_if_ready();
                let frame = match &*self.renderer.borrow() {
                    Some(renderer) if self.wants_frame() => Some([renderer.frame_handle()]),
                    _ => None,
                };
                let result = MsgWaitForMultipleObjectsEx(
                    frame.as_ref().map(|handles| &handles[..]),
                    wait,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                if frame.is_some() && result == WAIT_OBJECT_0 {
                    self.frame_ready.set(true);
                }
            }
        }
    }

    fn finish(&self) {
        if let Some(cancel) = self.wol_cancel.borrow_mut().take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.finished.set(true);
        // SAFETY: wakes the message loop, which may be waiting.
        let _ = unsafe { PostMessageW(Some(self.window), WM_NULL, WPARAM(0), LPARAM(0)) };
    }

    fn save_profile_thumbnail(&self) {
        if self.options.public {
            return;
        }
        let profile_id = self
            .options
            .profile_id
            .clone()
            .or_else(|| std::env::var(PROFILE_ID_ENV).ok());
        let Some(profile_id) = profile_id else {
            return;
        };
        let profile_id = profile_id.trim();
        if profile_id.is_empty() {
            return;
        }
        let snapshot = {
            let engine = self.engine.borrow();
            engine.as_ref().and_then(|e| e.frames.snapshot())
        };
        let Some((width, height, pixels)) = snapshot else {
            return;
        };
        match screenshot::encode_thumbnail_bmp(width, height, &pixels, 320, 180) {
            Ok(bmp) => {
                if let Err(error) =
                    crate::profiles::ProfileStore::open_default().save_thumbnail(profile_id, &bmp)
                {
                    tracing::debug!(%error, profile_id, "Unable to save profile thumbnail");
                }
            }
            Err(error) => tracing::debug!(%error, "Unable to encode profile thumbnail"),
        }
    }

    // ---- Connecting ----

    fn connect(&self) {
        if let Some(cancel) = self.wol_cancel.borrow_mut().take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.phase.set(Phase::Connecting);
        self.attempt.set(self.attempt.get() + 1);
        self.certificate_refused.set(false);
        self.certificate_asked.set(false);
        self.engine.take();
        self.local_scale.set(false);
        self.rdp_latency.set(None);
        self.sampled_at.set(Instant::now());
        self.stop_timer(TIMER_NETWORK);
        self.bar.set_network(Default::default());

        let wol_mac = self
            .options
            .wol_mac
            .as_deref()
            .and_then(crate::wol::parse_mac)
            .or_else(|| {
                std::env::var(WOL_MAC_ENV)
                    .ok()
                    .and_then(|value| crate::wol::parse_mac(&value))
            });
        if let Some(mac) = wol_mac
            && self.options.settings.gateway() != Gateway::Always
        {
            let cancel = Arc::new(AtomicBool::new(false));
            *self.wol_cancel.borrow_mut() = Some(cancel.clone());
            self.panel.show(
                &format!("Waking {} via Wake-on-LAN…", self.target.host),
                &["Cancel"],
            );
            let (host, port, window, attempt) = (
                self.target.host.clone(),
                self.target.port.unwrap_or(3389),
                self.window.0 as isize,
                self.attempt.get(),
            );
            std::thread::spawn(move || {
                let awake =
                    crate::wol::wake_and_wait(mac, &host, port, Duration::from_secs(45), &cancel);
                if !cancel.load(Ordering::Relaxed) {
                    // SAFETY: posting to a closed window is a harmless no-op.
                    let _ = unsafe {
                        PostMessageW(
                            Some(HWND(window as _)),
                            WM_WOL,
                            WPARAM(usize::from(awake)),
                            LPARAM(attempt),
                        )
                    };
                }
            });
            return;
        }
        self.continue_connect();
    }

    fn continue_connect(&self) {
        self.panel
            .show(&format!("Connecting to {}…", self.target.host), &["Cancel"]);
        match self.options.settings.gateway() {
            Gateway::Never => self.start(false),
            Gateway::Always => self.start(true),
            Gateway::Fallback => {
                // Finding out first avoids asking for a gateway login that is not needed.
                let (target, window, attempt) = (
                    self.target.clone(),
                    self.window.0 as isize,
                    self.attempt.get(),
                );
                std::thread::spawn(move || {
                    let direct = engine::answers_directly(&target);
                    // SAFETY: posting to a window that is gone fails and does nothing else.
                    let _ = unsafe {
                        PostMessageW(
                            Some(HWND(window as _)),
                            WM_ROUTE,
                            WPARAM(usize::from(direct)),
                            LPARAM(attempt),
                        )
                    };
                });
            }
        }
    }

    fn start(&self, through_gateway: bool) {
        self.through_gateway.set(through_gateway);
        let shared = self.options.settings.flag("promptcredentialonce");
        let ready = (!through_gateway || shared || self.have_login(Kind::Gateway, false))
            && self.have_login(Kind::Computer, false);
        if !ready {
            return self.finish();
        }
        if let Err(error) = self.start_engine() {
            self.end(&format!(
                "The connection could not be started.\n\n{}",
                crate::dialog::explain(&error)
            ));
        }
    }

    fn start_engine(&self) -> anyhow::Result<()> {
        if let Some(gateway) = self.gateway.as_ref().filter(|_| self.through_gateway.get()) {
            self.panel.show(
                &format!(
                    "Connecting to {} through {}…",
                    self.target.host, gateway.host
                ),
                &["Cancel"],
            );
        }
        let display = self.wanted_display();
        self.display.set(display);
        let multimon_monitors = self.selected_monitors();
        let monitors = if self.full_screen.get() && self.options.settings.flag("use multimon") {
            monitors::gcc_layout(&multimon_monitors)
        } else {
            None
        };
        self.sent_multimon.set(monitors.is_some());
        let computer = self.computer_login.borrow();
        let computer = &computer.as_ref().expect("asked for above").login;
        let gateway = self.gateway_login.borrow();
        // Without a login of its own the gateway gets the one of the computer.
        let gateway = gateway.as_ref().map_or(computer, |known| &known.login);
        let window = self.window.0 as isize;
        let engine = Engine::start(Start {
            settings: &self.options.settings,
            target: &self.target,
            server: computer,
            gateway: self
                .gateway
                .as_ref()
                .filter(|_| self.through_gateway.get())
                .map(|address| (address, gateway)),
            display,
            monitors,
            public: self.options.public,
            certificate_check: Arc::new(move |certificate, endpoint, problem| {
                let question = CertificateQuestion {
                    endpoint,
                    fingerprint: &fingerprint(certificate),
                    problem,
                };
                // SAFETY: the call returns after the window's thread has answered, so the question
                // outlives its use.
                let answer = unsafe {
                    SendMessageW(
                        HWND(window as _),
                        WM_CERTIFICATE,
                        None,
                        Some(LPARAM(std::ptr::from_ref(&question) as isize)),
                    )
                };
                answer.0 == 1
            }),
            window: self.window,
            wake_message: WM_WAKE,
        })?;
        *self.engine.borrow_mut() = Some(engine);
        Ok(())
    }

    fn login(&self, kind: Kind) -> (&RefCell<Option<Known>>, &str) {
        match kind {
            Kind::Computer => (&self.computer_login, &self.target.host),
            Kind::Gateway => (
                &self.gateway_login,
                self.gateway.as_ref().map_or("", |gateway| &gateway.host),
            ),
        }
    }

    /// Makes sure there is a login to try. Returns `false` when the user gives up.
    fn have_login(&self, kind: Kind, refused: bool) -> bool {
        let (slot, host) = self.login(kind);
        let settings = &self.options.settings;
        let previous = match refused {
            true => slot.take().map(|known| known.login),
            false if slot.borrow().is_some() => return true,
            false => credentials::load(kind, host),
        };
        let (user, domain) = settings.user();
        let in_file = Login {
            user,
            domain,
            password: String::new(),
        }
        .full_user();
        let same_user =
            |login: &Login| in_file.is_empty() || login.full_user().eq_ignore_ascii_case(&in_file);
        if !refused
            && !settings.flag("prompt for credentials")
            && let Some(login) = previous
                .as_ref()
                .filter(|login| kind == Kind::Gateway || same_user(login))
        {
            slot.replace(Some(Known {
                login: login.clone(),
                save: false,
            }));
            return true;
        }
        let user = match previous {
            Some(login) if refused || in_file.is_empty() => login.full_user(),
            _ => in_file,
        };
        let question = Question {
            kind,
            host,
            user: &user,
            may_save: !self.options.public,
            refused,
        };
        let Some((login, save)) = credentials::ask(&question, |prompt| self.ask(prompt)) else {
            return false;
        };
        slot.replace(Some(Known { login, save }));
        true
    }

    fn save_logins(&self) {
        for kind in [Kind::Computer, Kind::Gateway] {
            let (slot, host) = self.login(kind);
            if let Some(known) = &mut *slot.borrow_mut()
                && std::mem::take(&mut known.save)
                && let Err(error) = credentials::save(kind, host, &known.login)
            {
                tracing::warn!(%error, "Unable to save a login");
            }
        }
    }

    /// Shows a dialog over this window, which keeps drawing meanwhile.
    fn ask(&self, prompt: Prompt) -> Answer {
        self.set_modal(true);
        let answer = dialog::prompt(Some(self.window), prompt);
        self.set_modal(false);
        answer
    }

    fn accept_certificate(&self, question: &CertificateQuestion<'_>) -> bool {
        let CertificateQuestion {
            endpoint,
            fingerprint,
            problem,
        } = *question;
        let known = (endpoint.to_owned(), fingerprint.to_owned());
        if self.trusted_once.borrow().contains(&known) {
            return true;
        }
        let verdict = self.trust.borrow().check(endpoint, fingerprint);
        if verdict == Verdict::Accepted {
            return true;
        }
        let code = Some(("Fingerprint of the certificate", readable(fingerprint)));
        let problem = certificate_problem(problem);
        if !self.options.settings.may_accept_unverified_server() {
            self.certificate_refused.set(true);
            let heading = format!("{endpoint} cannot be verified.");
            let text = format!("{problem} These settings do not allow connecting anyway.");
            self.ask(Prompt {
                code,
                ..Prompt::message(Icon::Error, heading, text)
            });
            return false;
        }
        let changed = verdict == Verdict::Changed;
        let heading = match changed {
            true => format!("{endpoint} shows a different certificate than before."),
            false => format!("{endpoint} cannot be verified."),
        };
        let text = match changed {
            true => String::from(
                "This happens when the computer was reinstalled or its certificate was renewed. It also happens \
                 when somebody intercepts the connection, who would then get your password.",
            ),
            false => format!(
                "{problem} Connect only if you expect this, for example because the computer made its \
                 own certificate."
            ),
        };
        let Answer {
            button, checked, ..
        } = self.ask(Prompt {
            icon: if changed { Icon::Error } else { Icon::Warning },
            heading,
            text,
            code,
            table: &[],
            user: None,
            buttons: &["Connect", "Don't connect"],
            default: 1,
            checkbox: Some("Trust this certificate from now on").filter(|_| !self.options.public),
        });
        if button != Some(0) {
            self.certificate_refused.set(true);
            return false;
        }
        if checked && let Err(error) = self.trust.borrow_mut().accept(endpoint, fingerprint) {
            tracing::warn!(%error, "Unable to remember a certificate");
        }
        self.trusted_once.borrow_mut().push(known);
        self.certificate_asked.set(true);
        true
    }

    // ---- Events ----

    fn take_events(&self) {
        if let Some(engine) = &*self.engine.borrow() {
            engine.rearm();
            if engine
                .frames
                .ready
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                self.dirty.set(true);
            }
        }
        loop {
            let event = self
                .engine
                .borrow_mut()
                .as_mut()
                .and_then(Engine::next_event);
            let Some(event) = event else { break };
            self.on_event(event);
            if self.finished.get() {
                break;
            }
        }
    }

    fn on_event(&self, event: RdpOutputEvent) {
        match event {
            RdpOutputEvent::Connected | RdpOutputEvent::AutoReconnected => self.on_connected(),
            RdpOutputEvent::AutoReconnecting {
                attempt,
                maximum_attempts,
                response,
                ..
            } => {
                self.phase.set(Phase::Reconnecting);
                if let Some(engine) = self.engine.borrow().as_ref() {
                    engine.outbox.clear();
                }
                self.release_input();
                self.update_hook();
                let text = format!(
                    "The connection was lost.\nReconnecting, attempt {attempt} of {maximum_attempts}…"
                );
                self.panel.show(&text, &["Cancel"]);
                let _ = response.send(AutoReconnectDecision::Continue);
            }
            RdpOutputEvent::ConnectionFailure(error) => {
                tracing::warn!(error = %error.report(), "Connection failed");
                if self.certificate_refused.get() {
                    return self.finish();
                }
                let failure = engine::explain(&error, self.through_gateway.get());
                let shared = self.gateway_login.borrow().is_none();
                match failure.refused {
                    Some(kind) => {
                        let prompt_kind = if shared && kind == Kind::Gateway {
                            Kind::Computer
                        } else {
                            // If a shared login got past the gateway and only the computer
                            // refused it, keep the working gateway login and re-ask only for the
                            // computer.
                            if shared && self.through_gateway.get() && kind == Kind::Computer {
                                if let Some(known) = self.computer_login.borrow().as_ref() {
                                    self.gateway_login.replace(Some(Known {
                                        login: known.login.clone(),
                                        save: known.save,
                                    }));
                                }
                            }
                            kind
                        };
                        match self.have_login(prompt_kind, true) {
                            true => self.connect(),
                            false => self.finish(),
                        }
                    }
                    // The next attempt knows the certificate, so this repeats only once.
                    None if self.certificate_asked.get() => self.connect(),
                    None => self.end(&failure.text),
                }
            }
            RdpOutputEvent::Terminated(Ok(reason)) => {
                use ironrdp_session::GracefulDisconnectReason::{
                    Other, ServerInitiated, UserInitiated,
                };
                match reason {
                    // Signing out, or closing this window.
                    UserInitiated | ServerInitiated => self.finish(),
                    Other(reason) => self.end(&format!("The session ended.\n\n{reason}")),
                }
            }
            RdpOutputEvent::Terminated(Err(error)) => {
                tracing::warn!(error = %error.report(), "Session failed");
                self.end(&format!(
                    "The session ended because of an error.\n\n{}",
                    error.report()
                ));
            }
            RdpOutputEvent::NetworkCharacteristics { average_rtt_ms, .. } => {
                self.rdp_latency.set(Some((Instant::now(), average_rtt_ms)));
                if let Some(engine) = self.engine.borrow().as_ref() {
                    engine.metrics.network.peak_rdp_ms.fetch_max(
                        u64::from(average_rtt_ms),
                        std::sync::atomic::Ordering::Relaxed,
                    );
                }
            }
            RdpOutputEvent::DesktopSize(size) => {
                let requested = self.display.get();
                if (size.width, size.height) == (requested.width, requested.height) {
                    self.local_scale.set(false);
                    self.retry_fullscreen.set(false);
                }
            }
            RdpOutputEvent::LocalDisplayScaling(reason) => {
                tracing::warn!(?reason, "Keeping the current session and scaling locally");
                self.local_scale.set(true);
                self.dirty.set(true);
                if self.full_screen.get() && self.retry_fullscreen.replace(false) {
                    // One retry per transition. A server may have ignored a size change
                    // while the previous monitor layout was being applied.
                    self.send_size(true);
                }
            }
            RdpOutputEvent::DisplayResizeFallback(reason) => {
                tracing::warn!(?reason, "Reconnecting after incomplete display activation");
                self.local_scale.set(true);
                self.phase.set(Phase::Reconnecting);
                self.release_input();
                self.update_hook();
                self.panel
                    .show("Reconnecting after a display change…", &["Cancel"]);
            }
            RdpOutputEvent::PointerDefault => {
                // SAFETY: loads a system cursor.
                self.set_cursor(
                    unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
                    false,
                );
            }
            RdpOutputEvent::PointerHidden => self.set_cursor(HCURSOR::default(), false),
            RdpOutputEvent::PointerBitmap(pointer) => match cursor::create(&pointer) {
                Ok(cursor) => self.set_cursor(cursor, true),
                Err(error) => tracing::warn!(%error, "Unable to create a pointer"),
            },
            RdpOutputEvent::PointerPosition { x, y } => {
                // Moving the pointer is only polite while the user works in this window.
                if self.accepts_input() && self.is_pointer_inside() {
                    let (x, y) = self.view().to_window(x, y);
                    let mut point = POINT { x, y };
                    // SAFETY: plain calls on this window.
                    unsafe {
                        let _ = ClientToScreen(self.window, &mut point);
                        let _ = SetCursorPos(point.x, point.y);
                    }
                }
            }
            RdpOutputEvent::RdpeiInputState(state) => self.rdpei_state.set(state),
            RdpOutputEvent::TextInputArea(area) => {
                self.text_input_open.set(area.is_some());
                if let Some(area) = area {
                    self.position_ime(area.x, area.y, area.height);
                }
            }
            RdpOutputEvent::LogonError(error) => {
                tracing::warn!(?error, "The computer reported a logon problem")
            }
            _ => {}
        }
    }

    fn on_connected(&self) {
        self.phase.set(Phase::Connected);
        self.start_timer(TIMER_NETWORK, 1000);
        self.panel.hide();
        self.save_logins();
        self.update_hook();
        self.synchronize_toggles();
        // The window may have changed while the connection was made.
        self.start_timer(TIMER_RESIZE, RESIZE_DELAY_MS);
    }

    /// Shows why the session is over and offers to connect again.
    fn end(&self, text: &str) {
        self.stop_timer(TIMER_NETWORK);
        self.phase.set(Phase::Ended);
        self.release_input();
        self.update_hook();
        self.panel.show(text, &["Reconnect", "Close"]);
    }

    fn on_panel_button(&self, index: usize) {
        match (self.phase.get(), index) {
            (Phase::Ended, 0) => self.connect(),
            _ => self.finish(),
        }
    }

    // ---- Drawing ----

    fn client_size(&self) -> (u32, u32) {
        let mut area = RECT::default();
        // SAFETY: plain query on this window.
        let _ = unsafe { GetClientRect(self.window, &mut area) };
        (area.right as u32, area.bottom as u32)
    }

    fn view(&self) -> View {
        let desktop = self
            .renderer
            .borrow()
            .as_ref()
            .and_then(Renderer::desktop_size)
            .unwrap_or_default();
        View::new(
            self.client_size(),
            0,
            desktop,
            self.smart_sizing.get() || self.local_scale.get() || self.full_screen.get(),
        )
    }

    fn is_minimized(&self) -> bool {
        // SAFETY: plain query on this window.
        unsafe { IsIconic(self.window).as_bool() }
    }

    fn wants_frame(&self) -> bool {
        self.dirty.get() && !self.frame_ready.get() && !self.is_minimized()
    }

    fn draw_if_ready(&self) {
        if !self.dirty.get() || self.is_minimized() {
            return;
        }
        let upload = {
            let mut renderer = self.renderer.borrow_mut();
            let Some(renderer) = renderer.as_mut() else {
                return;
            };
            if !self.frame_ready.get() && !renderer.can_draw() {
                return;
            }
            self.frame_ready.set(false);
            self.dirty.set(false);
            self.engine
                .borrow()
                .as_ref()
                .map_or(Ok(()), |engine| engine.frames.upload(renderer))
        };
        if upload.is_err() {
            return self.check_drawing(upload);
        }
        let view = self.view();
        let result = match self.renderer.borrow_mut().as_mut() {
            Some(renderer) => renderer.draw(&view),
            None => return,
        };
        if result.is_ok()
            && let Some(engine) = self.engine.borrow().as_ref()
        {
            engine
                .metrics
                .frames
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.check_drawing(result);
    }

    fn check_drawing(&self, result: windows::core::Result<()>) {
        let Err(error) = result else { return };
        tracing::warn!(%error, "Drawing failed");
        if !is_device_lost(&error) {
            return;
        }
        // The desktop was only on the GPU that went away, so it has to come from the server again.
        self.renderer.take();
        match Renderer::new(self.window, self.client_size()) {
            Ok(renderer) => {
                self.renderer.replace(Some(renderer));
                self.frame_ready.set(false);
                self.dirty.set(true);
                if self.phase.get() != Phase::Ended {
                    self.connect();
                }
            }
            Err(error) => self.end(&format!("The graphics device stopped working.\n\n{error}")),
        }
    }

    // ---- Window ----

    fn place_window(&self) -> anyhow::Result<()> {
        let settings = &self.options.settings;
        // SAFETY: plain calls on this window; the strings are static.
        unsafe {
            if !settings.flag("enable text input") {
                ImmAssociateContext(self.window, HIMC::default());
            }
            self.bar.set_smart_sizing(self.smart_sizing.get());
            let menu = GetSystemMenu(self.window, false);
            InsertMenuW(
                menu,
                0,
                MF_BYPOSITION | MF_STRING,
                MENU_FULL_SCREEN,
                w!("Full screen\tCtrl+Alt+Break"),
            )?;
            InsertMenuW(
                menu,
                1,
                MF_BYPOSITION | MF_STRING,
                MENU_CTRL_ALT_DEL,
                w!("Send Ctrl+Alt+Del\tCtrl+Alt+End"),
            )?;
            InsertMenuW(
                menu,
                2,
                MF_BYPOSITION | MF_STRING,
                MENU_TYPE_CLIPBOARD,
                w!("Type clipboard as keystrokes"),
            )?;
            InsertMenuW(
                menu,
                3,
                MF_BYPOSITION | MF_STRING,
                MENU_SCREENSHOT,
                w!("Copy screenshot"),
            )?;
            InsertMenuW(
                menu,
                4,
                MF_BYPOSITION | MF_STRING,
                MENU_SMART_SIZING,
                w!("Toggle smart sizing"),
            )?;
            InsertMenuW(
                menu,
                5,
                MF_BYPOSITION | MF_STRING,
                MENU_RECONNECT,
                w!("Reconnect"),
            )?;
            InsertMenuW(menu, 6, MF_BYPOSITION | MF_SEPARATOR, 0, None)?;

            let dpi = GetDpiForWindow(self.window);
            let (_, work) = monitor_rects(self.window);
            let size = |key, fallback: i32| match settings.int(key) {
                0 => scale(fallback, dpi),
                value => value.clamp(200, 8192) as i32,
            };
            let mut outer = RECT {
                left: 0,
                top: 0,
                right: size("desktopwidth", 1280),
                bottom: size("desktopheight", 800),
            };
            AdjustWindowRectExForDpi(
                &mut outer,
                WS_OVERLAPPEDWINDOW,
                false,
                Default::default(),
                dpi,
            )?;
            let width = (outer.right - outer.left).min(work.right - work.left);
            let height = (outer.bottom - outer.top).min(work.bottom - work.top);
            let left = work.left + (work.right - work.left - width) / 2;
            let top = work.top + (work.bottom - work.top - height) / 2;
            SetWindowPos(
                self.window,
                None,
                left,
                top,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
            if settings.int("screen mode id") == 2 {
                self.set_full_screen(true);
            }
            let _ = ShowWindow(self.window, SW_SHOWNORMAL);
        }
        Ok(())
    }

    fn set_full_screen(&self, full_screen: bool) {
        if self.full_screen.replace(full_screen) == full_screen {
            return;
        }
        // SAFETY: plain calls on this window.
        unsafe {
            let visible = GetWindowLongPtrW(self.window, GWL_STYLE) & WS_VISIBLE.0 as isize;
            if full_screen {
                let mut placement = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                let _ = GetWindowPlacement(self.window, &mut placement);
                self.placement.set(placement);
                // Leave the maximized state before replacing the overlapped frame.
                if IsZoomed(self.window).as_bool() {
                    let _ = ShowWindow(
                        self.window,
                        windows::Win32::UI::WindowsAndMessaging::SW_RESTORE,
                    );
                }
                SetWindowLongPtrW(
                    self.window,
                    GWL_STYLE,
                    (WS_POPUP | WS_CLIPCHILDREN).0 as isize | visible,
                );
                let multi = self.options.settings.flag("use multimon")
                    || self.options.settings.flag("span monitors");
                let selected = self.selected_monitors();
                let (area, anchor) = if multi && selected.len() >= 2 {
                    let bounds = monitors::bounding_rect(&selected);
                    let primary = monitors::primary_rect(&selected);
                    let rel = RECT {
                        left: primary.left - bounds.left,
                        top: primary.top - bounds.top,
                        right: primary.right - bounds.left,
                        bottom: primary.bottom - bounds.top,
                    };
                    (bounds, Some(rel))
                } else {
                    (monitor_rects(self.window).0, None)
                };
                self.bar.set_anchor_rect(anchor);
                let _ = SetWindowPos(
                    self.window,
                    Some(HWND_TOP),
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                    SWP_FRAMECHANGED | SWP_NOOWNERZORDER,
                );
                if self.options.settings.flag("displayconnectionbar") {
                    self.bar.enter();
                }
            } else {
                self.bar.set_anchor_rect(None);
                self.bar.leave();
                SetWindowLongPtrW(
                    self.window,
                    GWL_STYLE,
                    (WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN).0 as isize | visible,
                );
                let _ = SetWindowPlacement(self.window, &self.placement.get());
                let flags =
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED;
                let _ = SetWindowPos(self.window, None, 0, 0, 0, 0, flags);
            }
        }
        // Frame changes can finish without a final WM_SIZE, particularly when the
        // restored window and monitor have the same dimensions.
        self.on_size();
        self.retry_fullscreen.set(full_screen);
        // This is a final monitor size, not an intermediate drag event.
        self.apply_size();
        self.update_hook();
    }

    fn selected_monitors(&self) -> Vec<monitors::MonitorInfo> {
        let all = monitors::enumerate();
        monitors::select(&all, self.options.settings.text("selectedmonitors"))
    }

    fn on_bar(&self, command: Command) {
        match command {
            Command::SendCtrlAltDel => {
                if self.phase.get() == Phase::Connected {
                    for event in ctrl_alt_delete() {
                        self.send(event);
                    }
                }
            }
            Command::TypeClipboard => self.type_clipboard(),
            Command::Screenshot => self.take_screenshot(),
            Command::ToggleSmartSizing => {
                let next = !self.smart_sizing.get();
                self.smart_sizing.set(next);
                self.bar.set_smart_sizing(next);
                self.dirty.set(true);
                self.draw_if_ready();
                self.bar.flash_message(if next {
                    "Smart sizing on"
                } else {
                    "Smart sizing off"
                });
            }
            Command::Reconnect => self.connect(),
            // SAFETY: plain call on this window.
            Command::Minimize => drop(unsafe { ShowWindow(self.window, SW_MINIMIZE) }),
            Command::Window => self.set_full_screen(false),
            Command::FullScreen => self.set_full_screen(true),
            Command::Close => self.finish(),
        }
    }

    fn type_clipboard(&self) {
        if self.phase.get() != Phase::Connected {
            self.bar.flash_message("Not connected");
            return;
        }
        let Some(text) = screenshot::read_clipboard_text(self.window) else {
            self.bar.flash_message("Clipboard is empty");
            return;
        };
        let events = type_text(&text);
        if events.is_empty() {
            self.bar.flash_message("Clipboard is empty");
            return;
        }
        for event in events {
            self.send(event);
        }
        self.bar.flash_message("Typed clipboard");
    }

    fn take_screenshot(&self) {
        let snapshot = self
            .engine
            .borrow()
            .as_ref()
            .and_then(|engine| engine.frames.snapshot());
        let Some((width, height, pixels)) = snapshot else {
            self.bar.flash_message("No frame to capture");
            return;
        };
        let copied = screenshot::copy_to_clipboard(self.window, width, height, &pixels);
        let saved = screenshot::save_to_pictures(&self.target.host, width, height, &pixels);
        match (copied, saved) {
            (Ok(()), Ok(path)) => {
                tracing::info!(path = %path.display(), "Saved remote desktop screenshot");
                self.bar.flash_message("Screenshot copied & saved");
            }
            (Ok(()), Err(error)) => {
                tracing::warn!(%error, "Copied screenshot but could not save to Pictures");
                self.bar.flash_message("Screenshot copied");
            }
            (Err(error), Ok(path)) => {
                tracing::warn!(%error, path = %path.display(), "Saved screenshot but clipboard failed");
                self.bar.flash_message("Screenshot saved");
            }
            (Err(error), Err(_)) => {
                tracing::warn!(%error, "Screenshot capture failed");
                self.bar.flash_message("Screenshot failed");
            }
        }
    }

    fn position_ime(&self, remote_x: i32, remote_y: i32, remote_height: u32) {
        let (x, y) = self.view().to_window(
            remote_x.clamp(0, i32::from(u16::MAX)) as u16,
            remote_y
                .saturating_add(remote_height as i32)
                .clamp(0, i32::from(u16::MAX)) as u16,
        );
        // SAFETY: acquires and releases the IME context for `self.window`.
        unsafe {
            let himc = ImmGetContext(self.window);
            if !himc.0.is_null() {
                let form = COMPOSITIONFORM {
                    dwStyle: CFS_POINT,
                    ptCurrentPos: POINT { x, y },
                    ..Default::default()
                };
                let _ = ImmSetCompositionWindow(himc, &form);
                let _ = ImmReleaseContext(self.window, himc);
            }
        }
    }

    fn on_ime_composition(&self, lparam: LPARAM) -> bool {
        if !self.accepts_input() || (lparam.0 as u32 & GCS_RESULTSTR.0) == 0 {
            return false;
        }
        // SAFETY: reads the IME committed UTF-16 string and releases the context.
        let committed = unsafe {
            let himc = ImmGetContext(self.window);
            if himc.0.is_null() {
                return false;
            }
            let bytes = ImmGetCompositionStringW(himc, GCS_RESULTSTR, None, 0);
            let text = if bytes > 0 {
                let mut units = vec![0u16; (bytes as usize) / 2];
                let read = ImmGetCompositionStringW(
                    himc,
                    GCS_RESULTSTR,
                    Some(units.as_mut_ptr().cast()),
                    bytes as u32,
                );
                if read > 0 {
                    units.truncate((read as usize) / 2);
                    Some(String::from_utf16_lossy(&units))
                } else {
                    None
                }
            } else {
                None
            };
            let _ = ImmReleaseContext(self.window, himc);
            text
        };
        let Some(text) = committed.filter(|s| !s.is_empty()) else {
            return false;
        };
        let sent_via_rdpetxt = self.text_input_open.get()
            && self.engine.borrow().as_ref().is_some_and(|engine| {
                engine
                    .input
                    .try_send(RdpInputEvent::CommitText(text.clone()))
                    .is_ok()
            });
        if !sent_via_rdpetxt {
            for unit in text.encode_utf16() {
                for event in unicode(unit) {
                    self.send(event);
                }
            }
        }
        true
    }

    fn start_timer(&self, timer: usize, milliseconds: u32) {
        // SAFETY: the timer ends with the window.
        unsafe { SetTimer(Some(self.window), timer, milliseconds, None) };
    }

    fn stop_timer(&self, timer: usize) {
        // SAFETY: stopping a timer that does not run is harmless.
        let _ = unsafe { KillTimer(Some(self.window), timer) };
    }

    fn set_modal(&self, modal: bool) {
        self.modal.set(modal);
        match modal {
            true => self.start_timer(TIMER_MODAL, 15),
            false => self.stop_timer(TIMER_MODAL),
        }
    }

    fn on_size(&self) {
        if self.is_minimized() {
            return;
        }
        let size = self.client_size();
        let result = self
            .renderer
            .borrow_mut()
            .as_mut()
            .map_or(Ok(()), |renderer| renderer.resize(size));
        self.check_drawing(result);
        self.dirty.set(true);
        // If DXGI loses its ready notification across a resize, allow one present.
        self.start_timer(TIMER_RESTORE, 500);
        self.bar.layout();
        self.panel.layout();
        self.start_timer(TIMER_RESIZE, RESIZE_DELAY_MS);
        if self.modal.get() {
            self.draw_if_ready();
        }
    }

    /// The desktop size to ask for: the window's, or the one in the settings when it is fixed.
    fn wanted_display(&self) -> Display {
        let settings = &self.options.settings;
        // SAFETY: plain query on this window.
        let dpi = unsafe { GetDpiForWindow(self.window) };
        let (width, height) = (settings.int("desktopwidth"), settings.int("desktopheight"));
        if !settings.flag("dynamic resolution") && width > 0 && height > 0 {
            return Display::new(width as i32, height as i32, dpi);
        }
        let (width, height) = self.client_size();
        Display::new(width as i32, height as i32, dpi)
    }

    fn apply_size(&self) {
        self.stop_timer(TIMER_RESIZE);
        self.send_size(false);
    }

    fn send_size(&self, retry: bool) {
        let display = self.wanted_display();
        let want_multimon = self.full_screen.get() && self.options.settings.flag("use multimon");
        let layout = if want_multimon {
            monitors::display_control_layout(&self.selected_monitors())
        } else {
            None
        };
        let is_multimon = layout.is_some();
        if self.phase.get() != Phase::Connected
            || !self.options.settings.flag("dynamic resolution")
            || self.is_minimized()
            || (!retry && display == self.display.get() && is_multimon == self.sent_multimon.get())
        {
            return;
        }
        let event = match layout {
            Some(layout) => RdpInputEvent::MonitorLayout(layout),
            None => RdpInputEvent::Resize {
                width: display.width,
                height: display.height,
                scale_factor: display.scale,
                physical_size: None,
            },
        };
        let sent = self
            .engine
            .borrow()
            .as_ref()
            .is_some_and(|engine| engine.input.try_send(event).is_ok());
        match sent {
            true => {
                let requested = display;
                tracing::info!(?requested, is_multimon, retry, "Requested session size");
                self.display.set(display);
                self.sent_multimon.set(is_multimon);
            }
            false => self.start_timer(TIMER_RESIZE, RESIZE_DELAY_MS),
        }
    }

    // ---- Input ----

    fn accepts_input(&self) -> bool {
        // SAFETY: plain query.
        self.phase.get() == Phase::Connected && unsafe { GetFocus() } == self.window
    }

    fn send(&self, event: FastPathInputEvent) {
        if let Some(engine) = &*self.engine.borrow() {
            engine.outbox.push(event);
        }
    }

    /// Sends what waits. Returns how many milliseconds later to look again.
    fn send_pending_input(&self) -> u32 {
        if self.pending_move.get().is_none() {
            return INFINITE;
        }
        match self.last_move.get().map(|last| last.elapsed()) {
            Some(elapsed) if elapsed < MOVE_INTERVAL => {
                (MOVE_INTERVAL - elapsed).as_millis() as u32 + 1
            }
            _ => {
                self.flush_move();
                INFINITE
            }
        }
    }

    fn flush_move(&self) {
        if let Some(position) = self.pending_move.take() {
            let event = self.mouse.borrow_mut().move_to(position);
            if let Some(event) = event {
                self.last_move.set(Some(Instant::now()));
                self.send(event);
            }
        }
    }

    fn on_key(&self, key: Key) {
        self.flush_move();
        let action = self.keyboard.borrow_mut().key(key);
        match action {
            KeyAction::Send(events) => events.into_iter().for_each(|event| self.send(event)),
            KeyAction::ToggleFullScreen => self.set_full_screen(!self.full_screen.get()),
        }
    }

    fn release_input(&self) {
        self.pending_move.set(None);
        let keys = self.keyboard.borrow_mut().release_all();
        let buttons = self.mouse.borrow_mut().release_all();
        keys.into_iter()
            .chain(buttons)
            .for_each(|event| self.send(event));
        let pointer_cancels = self.pointer_tracker.borrow_mut().cancel_all();
        if !pointer_cancels.is_empty()
            && let Some(engine) = &*self.engine.borrow()
        {
            for event in pointer_cancels {
                let _ = engine.input.try_send(event);
            }
        }
        // SAFETY: plain calls; only this window's own capture is released.
        unsafe {
            if GetCapture() == self.window {
                let _ = ReleaseCapture();
            }
        }
    }

    /// Tells the remote computer which toggle keys are on here.
    fn synchronize_toggles(&self) {
        if !self.accepts_input() {
            return;
        }
        // SAFETY: plain queries.
        let is_on = |key: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY| unsafe {
            GetKeyState(i32::from(key.0)) & 1 != 0
        };
        self.send(toggle_keys(
            is_on(VK_SCROLL),
            is_on(VK_NUMLOCK),
            is_on(VK_CAPITAL),
        ));
    }

    /// Takes all keys before Windows does while the settings say so, which is how Alt+Tab and the
    /// Windows key reach the remote computer.
    fn update_hook(&self) {
        let wanted = match self.options.settings.int("keyboardhook") {
            0 => false,
            1 => true,
            _ => self.full_screen.get(),
        };
        if !wanted || !self.accepts_input() {
            return self.unhook();
        }
        if self.hook.get().is_invalid() {
            HOOKED.set(self.window);
            // SAFETY: the procedure is part of this program and runs on this thread.
            match unsafe {
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), Some(instance()), 0)
            } {
                Ok(hook) => self.hook.set(hook),
                Err(error) => tracing::warn!(%error, "Windows keeps its own key combinations"),
            }
        }
    }

    fn unhook(&self) {
        let hook = self.hook.take();
        if !hook.is_invalid() {
            // SAFETY: this thread installed the hook.
            let _ = unsafe { UnhookWindowsHookEx(hook) };
        }
    }

    fn on_mouse(&self, message: u32, wparam: WPARAM, lparam: LPARAM) {
        if self.phase.get() != Phase::Connected {
            return;
        }
        let (x, y) = (
            i32::from(lparam.0 as i16),
            i32::from((lparam.0 >> 16) as i16),
        );
        if message == WM_MOUSEMOVE && !self.mouse.borrow().is_dragging() {
            self.bar.on_pointer((x, y));
        }
        let position = self.view().to_remote(x, y);
        let extra = if (wparam.0 >> 16) & 0xFFFF == 1 {
            Button::Back
        } else {
            Button::Forward
        };
        let (button, down) = match message {
            WM_LBUTTONDOWN => (Button::Left, true),
            WM_LBUTTONUP => (Button::Left, false),
            WM_RBUTTONDOWN => (Button::Right, true),
            WM_RBUTTONUP => (Button::Right, false),
            WM_MBUTTONDOWN => (Button::Middle, true),
            WM_MBUTTONUP => (Button::Middle, false),
            WM_XBUTTONDOWN => (extra, true),
            WM_XBUTTONUP => (extra, false),
            _ => return self.pending_move.set(Some(position)),
        };
        self.flush_move();
        let event = self.mouse.borrow_mut().button(button, down, position);
        let dragging = self.mouse.borrow().is_dragging();
        // SAFETY: plain calls on this window.
        unsafe {
            if down {
                // Keeps a drag that leaves the window.
                SetCapture(self.window);
            } else if !dragging && GetCapture() == self.window {
                let _ = ReleaseCapture();
            }
        }
        if let Some(event) = event {
            self.send(event);
        }
    }

    fn on_wheel(&self, wparam: WPARAM, horizontal: bool) {
        if self.phase.get() != Phase::Connected {
            return;
        }
        self.flush_move();
        let events = self
            .mouse
            .borrow()
            .wheel((wparam.0 >> 16) as i16, horizontal);
        events.into_iter().for_each(|event| self.send(event));
    }

    fn is_pointer_inside(&self) -> bool {
        let mut point = POINT::default();
        let (width, height) = self.client_size();
        // SAFETY: plain calls.
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut point).is_ok()
                && ScreenToClient(self.window, &mut point).as_bool()
                && (0..width as i32).contains(&point.x)
                && (0..height as i32).contains(&point.y)
        }
    }

    /// `owned` cursors are destroyed when the next one replaces them.
    fn set_cursor(&self, cursor: HCURSOR, owned: bool) {
        self.cursor.set(cursor);
        if self.phase.get() == Phase::Connected && self.is_pointer_inside() {
            // SAFETY: the cursor was just made or loaded.
            unsafe { SetCursor(Some(cursor)) };
        }
        if let Some(previous) = self.own_cursor.replace(owned.then_some(cursor)) {
            // SAFETY: this program made the cursor, and it is no longer shown.
            let _ = unsafe { DestroyCursor(previous) };
        }
    }

    // ---- Messages ----

    /// Returns `None` for messages that Windows should handle.
    fn on_message(&self, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match message {
            WM_WAKE => self.take_events(),
            WM_ROUTE => {
                if lparam.0 == self.attempt.get() && self.phase.get() == Phase::Connecting {
                    self.start(wparam.0 == 0);
                }
            }
            WM_WOL => {
                if lparam.0 == self.attempt.get() && self.phase.get() == Phase::Connecting {
                    self.wol_cancel.borrow_mut().take();
                    self.continue_connect();
                }
            }
            WM_CERTIFICATE => {
                // SAFETY: the sender waits for this answer, so the question is alive.
                let question = unsafe { &*(lparam.0 as *const CertificateQuestion<'_>) };
                return Some(LRESULT(isize::from(self.accept_certificate(question))));
            }
            WM_BAR => {
                if let Some(command) = Command::from_index(wparam.0) {
                    self.on_bar(command);
                }
            }
            WM_COMMAND => self.on_panel_button(wparam.0 & 0xFFFF),
            WM_CLOSE => self.finish(),
            WM_PAINT => {
                // SAFETY: tells Windows that this area is taken care of.
                let _ = unsafe { ValidateRect(Some(self.window), None) };
                self.dirty.set(true);
            }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            WM_SETTINGCHANGE => {
                // The colours may have changed.
                titlebar::apply_theme(self.window);
                self.bar.layout();
                self.panel.layout();
                return None;
            }
            WM_SIZE => self.on_size(),
            WM_DPICHANGED => {
                win::set_taskbar_icon(self.window);
                if !self.full_screen.get() {
                    // SAFETY: Windows passes the rectangle it suggests.
                    let area = unsafe { *(lparam.0 as *const RECT) };
                    let (width, height) = (area.right - area.left, area.bottom - area.top);
                    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                    // SAFETY: plain call on this window.
                    let _ = unsafe {
                        SetWindowPos(self.window, None, area.left, area.top, width, height, flags)
                    };
                }
                self.start_timer(TIMER_RESIZE, RESIZE_DELAY_MS);
            }
            WM_ENTERSIZEMOVE | WM_ENTERMENULOOP => self.set_modal(true),
            WM_EXITSIZEMOVE | WM_EXITMENULOOP => self.set_modal(false),
            WM_TIMER if wparam.0 == TIMER_NETWORK => {
                let now = Instant::now();
                let elapsed = now.duration_since(self.sampled_at.replace(now));
                let sample = self.engine.borrow().as_ref().map(|engine| {
                    engine.metrics.network.sample(
                        elapsed,
                        self.through_gateway.get(),
                        self.rdp_latency.get(),
                    )
                });
                if let Some(sample) = sample {
                    self.bar.set_network(sample);
                }
            }
            WM_TIMER if wparam.0 == TIMER_RESIZE => self.apply_size(),
            WM_TIMER if wparam.0 == TIMER_RESTORE => {
                self.stop_timer(TIMER_RESTORE);
                if self.wants_frame() {
                    tracing::warn!("Retrying presentation after window resize");
                    self.frame_ready.set(true);
                    self.draw_if_ready();
                }
            }
            WM_TIMER if wparam.0 == TIMER_MODAL => self.draw_if_ready(),
            WM_SYSCOMMAND if wparam.0 == MENU_FULL_SCREEN => {
                self.set_full_screen(!self.full_screen.get());
            }
            WM_SYSCOMMAND if wparam.0 == MENU_CTRL_ALT_DEL => {
                self.on_bar(Command::SendCtrlAltDel);
            }
            WM_SYSCOMMAND if wparam.0 == MENU_TYPE_CLIPBOARD => {
                self.on_bar(Command::TypeClipboard);
            }
            WM_SYSCOMMAND if wparam.0 == MENU_SCREENSHOT => {
                self.on_bar(Command::Screenshot);
            }
            WM_SYSCOMMAND if wparam.0 == MENU_SMART_SIZING => {
                self.on_bar(Command::ToggleSmartSizing);
            }
            WM_SYSCOMMAND if wparam.0 == MENU_RECONNECT => {
                self.on_bar(Command::Reconnect);
            }
            WM_SETFOCUS => {
                self.synchronize_toggles();
                self.update_hook();
            }
            WM_KILLFOCUS => {
                self.release_input();
                self.unhook();
            }
            WM_SETCURSOR
                if lparam.0 as u32 & 0xFFFF == HTCLIENT && wparam.0 == self.window.0 as usize =>
            {
                if self.phase.get() != Phase::Connected {
                    return None;
                }
                // SAFETY: the cursor lives until `set_cursor` replaces it.
                unsafe { SetCursor(Some(self.cursor.get())) };
                return Some(LRESULT(1));
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP
            | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP => {
                self.on_mouse(message, wparam, lparam)
            }
            WM_MOUSEWHEEL => self.on_wheel(wparam, false),
            WM_MOUSEHWHEEL => self.on_wheel(wparam, true),
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERCAPTURECHANGED => {
                if self.phase.get() != Phase::Connected {
                    return None;
                }
                let event = pointer::translate_pointer_message(
                    self.window,
                    message,
                    wparam,
                    self.rdpei_state.get(),
                    self.view(),
                    &mut self.pointer_tracker.borrow_mut(),
                )?;
                if let Some(engine) = &*self.engine.borrow() {
                    let _ = engine.input.try_send(event);
                }
            }
            WM_IME_COMPOSITION => {
                if self.on_ime_composition(lparam) {
                    return Some(LRESULT(0));
                }
                return None;
            }
            WM_CHAR => {
                if self.accepts_input() {
                    unicode(wparam.0 as u16)
                        .into_iter()
                        .for_each(|event| self.send(event));
                }
            }
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
                let virtual_key = wparam.0 as u16;
                // The hook has sent this key already. Typed characters arrive as WM_CHAR.
                if self.hook.get().is_invalid()
                    && self.accepts_input()
                    && virtual_key != VK_PACKET.0
                {
                    self.on_key(Key {
                        virtual_key,
                        scan_code: scan_code(virtual_key, (lparam.0 >> 16) as u8),
                        extended: lparam.0 & (1 << 24) != 0,
                        up: matches!(message, WM_KEYUP | WM_SYSKEYUP),
                    });
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// Returns whether the key must not reach Windows.
    fn on_hooked_key(&self, key: &KBDLLHOOKSTRUCT) -> bool {
        // 0x200 marks the Ctrl that Windows adds to AltGr on some layouts; the remote one adds its own.
        if !self.accepts_input()
            || key.vkCode == u32::from(VK_PACKET.0)
            || key.scanCode & 0x200 != 0
        {
            return false;
        }
        let virtual_key = key.vkCode as u16;
        self.on_key(Key {
            virtual_key,
            scan_code: scan_code(virtual_key, key.scanCode as u8),
            extended: key.flags.contains(LLKHF_EXTENDED),
            up: key.flags.contains(LLKHF_UP),
        });
        // The lights on this keyboard should keep following the toggle keys.
        ![VK_CAPITAL, VK_NUMLOCK, VK_SCROLL]
            .iter()
            .any(|toggle| toggle.0 == virtual_key)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(cursor) = self.own_cursor.take() {
            // SAFETY: this program made the cursor, and its window is going away.
            let _ = unsafe { DestroyCursor(cursor) };
        }
    }
}

/// Programs that type for the user may leave the scan code out.
fn scan_code(virtual_key: u16, reported: u8) -> u8 {
    match reported {
        // SAFETY: plain query.
        0 => unsafe { MapVirtualKeyW(u32::from(virtual_key), MAPVK_VK_TO_VSC_EX) as u8 },
        code => code,
    }
}

extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: only `run` attaches state to this class, and it detaches it before dropping it.
    let session = unsafe { attached::<Session>(window) };
    if let Some(result) = session.and_then(|session| session.on_message(message, wparam, lparam)) {
        return result;
    }
    // SAFETY: the arguments are the ones this procedure got.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == 0 {
        // SAFETY: Windows passes a key for code 0. The hook is removed before the state is detached.
        let swallow = unsafe {
            attached::<Session>(HOOKED.get()).is_some_and(|session| {
                session.on_hooked_key(&*(lparam.0 as *const KBDLLHOOKSTRUCT))
            })
        };
        if swallow {
            return LRESULT(1);
        }
    }
    // SAFETY: the arguments are the ones this procedure got.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Says in plain words what the TLS library found wrong with a certificate.
fn certificate_problem(problem: &str) -> Cow<'_, str> {
    let known = [
        (
            "UnknownIssuer",
            "Its certificate does not come from an authority that this PC trusts.",
        ),
        ("NotValidForName", "Its certificate is for another name."),
        ("NotValidYet", "Its certificate is not valid yet."),
        ("Expired", "Its certificate has expired."),
        ("Revoked", "Its certificate was revoked."),
    ];
    match known.iter().find(|(name, _)| problem.contains(name)) {
        Some((_, text)) => Cow::Borrowed(text),
        None => Cow::Owned(format!("Its certificate was refused: {problem}.")),
    }
}

/// Splits a fingerprint into groups of 8 on two lines. A dialog cuts off one long word.
fn readable(fingerprint: &str) -> String {
    let (first, second) = fingerprint
        .split_at_checked(fingerprint.len() / 2)
        .unwrap_or((fingerprint, ""));
    [first, second]
        .map(|line| {
            line.as_bytes()
                .chunks(8)
                .map(String::from_utf8_lossy)
                .collect::<Vec<_>>()
                .join(" ")
        })
        .join("\n")
}
