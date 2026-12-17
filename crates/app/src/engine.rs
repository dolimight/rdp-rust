//! Runs the IronRDP client on its own threads and hands its events to the window.

use std::net::ToSocketAddrs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use ironrdp_cfg::{AudioMode, DriveRedirection};
use ironrdp_client::camera::CameraConfig;
use ironrdp_client::config::{
    AudioQualityMode, ClipboardType, Config, ConfigBuilder, Destination, RemoteGuardMode,
    TransportKind, VmConnectMode,
};
use ironrdp_client::output_channel::output_channel;
use ironrdp_client::rdp::{RdpClient, RdpInputEvent, RdpInputSender, RdpOutputEvent};
use ironrdp_cliprdr::backend::{ClipboardMessage, ClipboardMessageProxy};
use ironrdp_cliprdr_native::WinClipboard;
use ironrdp_connector::{ConnectorError, ConnectorErrorKind};
use ironrdp_mstsgu::GwErrorKind;
use ironrdp_pdu::gcc::ClientMonitorData;
use ironrdp_pdu::gcc::ConnectionType;
use ironrdp_pdu::rdp::capability_sets::MajorPlatformType;
use ironrdp_pdu::rdp::client_info::PerformanceFlags;
use ironrdp_rdpdr_native::{
    FileRdpdrPrinterCacheStore, LogicalDriveChange, LogicalDriveSelection, LogicalDriveWatcher,
    PortSelection, WindowsPortRedirection, WindowsPrinterRedirection, WindowsPrinterSelection,
    WindowsRdpdrBackendFactory,
};
use rdp_rust_core::address::Address;
use rdp_rust_core::settings::Settings;
use tokio::sync::mpsc::{Receiver, channel, error::TrySendError};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardType};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::credentials::{Kind, Login};
use crate::input::Outbox;
use crate::render::Region;
use crate::streams::{Frames, Metrics};
use crate::win::local_directory;

/// Events the window has not taken yet. Beyond this the engine waits, so a slow window slows the
/// server down instead of filling memory.
const EVENT_CAPACITY: usize = 64;

pub type CertificateCheck = ironrdp_tls::CertificateValidationCallback;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Display {
    pub width: u16,
    pub height: u16,
    /// Percent.
    pub scale: u32,
}

impl Display {
    /// Makes the size one the display control channel accepts: 200 to 8192, with an even width.
    pub fn new(width: i32, height: i32, dpi: u32) -> Self {
        Self {
            width: (width.clamp(200, 8192) as u16) & !1,
            height: height.clamp(200, 8192) as u16,
            scale: (dpi * 100 / 96).clamp(100, 500),
        }
    }
}

pub struct Start<'a> {
    pub settings: &'a Settings,
    pub target: &'a Address,
    pub server: &'a Login,
    /// The gateway to go through and the login for it.
    pub gateway: Option<(&'a Address, &'a Login)>,
    pub display: Display,
    /// Optional multi-monitor topology when spanning multiple displays in full screen.
    pub monitors: Option<ClientMonitorData>,
    /// Keep nothing on this computer.
    pub public: bool,
    pub certificate_check: CertificateCheck,
    pub window: HWND,
    /// Posted to `window` when events are waiting.
    pub wake_message: u32,
}

pub struct Engine {
    pub input: RdpInputSender,
    pub outbox: Arc<Outbox>,
    pub frames: Arc<Frames>,
    pub metrics: Arc<Metrics>,
    events: Option<Receiver<RdpOutputEvent>>,
    woken: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    // Both serve the connection until it ends.
    _clipboard: Option<WinClipboard>,
    _drives: Option<LogicalDriveWatcher>,
}

impl Engine {
    /// Starts connecting. Must be called on the window's thread, after `OleInitialize`.
    pub fn start(start: Start<'_>) -> anyhow::Result<Self> {
        let config = config(&start)?;
        let settings = start.settings;
        let retries = match settings.flag("autoreconnection enabled") {
            true => settings.int("autoreconnect max retries").clamp(0, 200) as u32,
            false => 0,
        };
        let (output, mut received) = output_channel(4);
        let mut client = RdpClient::new(config, output)
            .with_auto_reconnect(retries)
            .with_desktop_updates();
        let input = client.input_sender();

        let mut clipboard = None;
        if settings.flag("redirectclipboard") {
            let shared = WinClipboard::with_file_transfer(ClipboardSender(input.clone()), true)
                .context("The clipboard is not available")?;
            client = client.with_cliprdr_backend_factory(shared.backend_factory());
            clipboard = Some(shared);
        }
        let (devices, drives) = devices(settings, start.target, start.public, &input)?;
        if let Some(devices) = devices {
            client = client.with_rdpdr_backend_factory(Box::new(devices));
        }

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .context("Unable to start the network threads")?;
        let (sender, events) = channel(EVENT_CAPACITY);
        let woken = Arc::new(AtomicBool::new(false));
        let (window, message) = (start.window.0 as isize, start.wake_message);
        let wake = {
            let woken = Arc::clone(&woken);
            move || {
                if !woken.swap(true, Ordering::AcqRel) {
                    // SAFETY: posting to a window that is gone fails and does nothing else.
                    let _ = unsafe {
                        PostMessageW(Some(HWND(window as _)), message, WPARAM(0), LPARAM(0))
                    };
                }
            }
        };
        let frames = Arc::new(Frames::default());
        let metrics = Arc::new(Metrics::default());
        let outbox = Arc::new(Outbox::default());
        let input_task = runtime.spawn(outbox.clone().run(input.clone(), metrics.clone()));
        let stats = metrics.clone();
        let timing_input = input.clone();
        runtime.spawn(async move { stats.report(timing_input).await });
        let display = frames.clone();
        let stats = metrics.clone();
        let forwarder = runtime.spawn(async move {
            while let Some(event) = received.recv().await {
                let event = match event {
                    RdpOutputEvent::DesktopUpdate(update) => {
                        let (pixels, w, h, r) = update.into_parts();
                        let area = Region {
                            left: r.left,
                            top: r.top,
                            right: r.right + 1,
                            bottom: r.bottom + 1,
                        };
                        stats.updates.fetch_add(1, Ordering::Relaxed);
                        if display.apply((w.get(), h.get()), area, pixels) {
                            wake();
                        }
                        continue;
                    }
                    RdpOutputEvent::Image {
                        buffer,
                        width,
                        height,
                    } => {
                        let (w, h) = (width.get(), height.get());
                        stats.updates.fetch_add(1, Ordering::Relaxed);
                        if display.apply(
                            (w, h),
                            Region {
                                left: 0,
                                top: 0,
                                right: w,
                                bottom: h,
                            },
                            buffer,
                        ) {
                            wake();
                        }
                        continue;
                    }
                    event => event,
                };
                if sender.send(event).await.is_err() {
                    return;
                }
                wake();
            }
            drop(sender);
            wake();
        });
        let counters = metrics.clone();
        let observer: ironrdp_mstsgu::traffic::Observer = Arc::new(move |socket, down, up| {
            counters.network.observe(socket, down, up);
        });
        let thread = std::thread::Builder::new()
            .name("rdp".into())
            .spawn(move || {
                runtime.block_on(ironrdp_mstsgu::traffic::OBSERVER.scope(observer, client.run()));
                input_task.abort();
                let _ = runtime.block_on(forwarder);
                runtime.shutdown_timeout(Duration::from_millis(500));
            })
            .context("Unable to start the connection thread")?;
        Ok(Self {
            input,
            outbox,
            frames,
            metrics,
            events: Some(events),
            woken,
            thread: Some(thread),
            _clipboard: clipboard,
            _drives: drives,
        })
    }

    /// Call before taking events, so that a later one posts the wake message again.
    pub fn rearm(&self) {
        self.woken.store(false, Ordering::Release);
    }

    pub fn next_event(&mut self) -> Option<RdpOutputEvent> {
        self.events.as_mut()?.try_recv().ok()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.input.request_close();
        // A forwarder that waits for room gives up once nobody takes events.
        self.events = None;
        let Some(thread) = self.thread.take() else {
            return;
        };
        let deadline = Instant::now() + Duration::from_millis(700);
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Translates the settings one by one.
///
/// IronRDP can read a whole `.rdp` file itself, but it also understands private keys that turn TLS
/// off or load plug-ins. A file from somebody else must not reach those.
fn config(start: &Start<'_>) -> anyhow::Result<Config> {
    let settings = start.settings;
    let mut performance = PerformanceFlags::empty();
    for (key, flag) in [
        ("disable wallpaper", PerformanceFlags::DISABLE_WALLPAPER),
        (
            "disable full window drag",
            PerformanceFlags::DISABLE_FULLWINDOWDRAG,
        ),
        (
            "disable menu anims",
            PerformanceFlags::DISABLE_MENUANIMATIONS,
        ),
        ("disable themes", PerformanceFlags::DISABLE_THEMING),
        (
            "disable cursor setting",
            PerformanceFlags::DISABLE_CURSORSETTINGS,
        ),
        (
            "allow font smoothing",
            PerformanceFlags::ENABLE_FONT_SMOOTHING,
        ),
        (
            "allow desktop composition",
            PerformanceFlags::ENABLE_DESKTOP_COMPOSITION,
        ),
    ] {
        performance.set(flag, settings.flag(key));
    }
    let drives = DriveRedirection::parse(settings.text("drivestoredirect"));
    let printers = settings.flag("redirectprinters");
    let ports = settings.flag("redirectcomports");
    let smart_cards = settings.flag("redirectsmartcards");
    let computer = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "rdp-rust".into());
    // SAFETY: both calls only read the state of this thread and of the keyboard.
    let (layout, function_keys) =
        unsafe { (GetKeyboardLayout(0).0 as usize as u32, GetKeyboardType(2)) };

    let mut builder = ConfigBuilder::new()
        .with_destination(Destination::from_parts(
            &start.target.host,
            start.target.port.unwrap_or(3389),
        ))
        .with_username(&start.server.user)
        .with_password(&start.server.password)
        .with_client_name(computer)
        .with_client_build(26100)
        .with_client_dir("C:\\Windows\\System32\\mstscax.dll")
        .with_platform(MajorPlatformType::WINDOWS)
        .with_keyboard_layout(keyboard_layout(layout))
        .with_keyboard_functional_keys_count(u32::try_from(function_keys).unwrap_or(12))
        .with_certificate_validation(ironrdp_tls::CertificateValidation::Strict)
        .with_certificate_validation_callback(Arc::clone(&start.certificate_check))
        .with_credssp(settings.flag("enablecredsspsupport"))
        .with_autologon(
            !start.server.password.is_empty()
                && !settings.flag("restricted admin")
                && !settings.flag("remote guard"),
        )
        .with_restricted_admin(settings.flag("restricted admin") && !settings.flag("remote guard"))
        .with_administrative_session(settings.flag("administrative session"))
        .with_use_redirection_server_name(settings.flag("use redirection server name"))
        .with_udp_transport(settings.flag("use udp transport"))
        .with_graphics_pipeline(settings.flag("use graphics pipeline"))
        .with_text_input(settings.flag("enable text input"))
        .with_max_touch_contacts(ironrdp_client::rdp::RDPEI_MAX_TOUCH_CONTACTS)
        .with_desktop_width(start.display.width)
        .with_desktop_height(start.display.height)
        .with_desktop_scale_factor(start.display.scale)
        .with_device_scale_factor(match start.display.scale {
            180.. => 180,
            140.. => 140,
            _ => 100,
        })
        .with_color_depth(if settings.int("session bpp") > 16 {
            32
        } else {
            16
        })
        .with_compression(settings.flag("compression"))
        .with_connection_type(
            u8::try_from(settings.int("connection type"))
                .ok()
                .and_then(ConnectionType::from_specified)
                .unwrap_or(ConnectionType::Autodetect),
        )
        .with_performance_flags(performance)
        .with_audio_mode(match settings.int("audiomode") {
            0 => AudioMode::RedirectToClient,
            1 => AudioMode::PlayOnServer,
            _ => AudioMode::Disabled,
        })
        .with_audio_capture(settings.flag("audiocapturemode"))
        .with_audio_quality_mode(match settings.int("audioqualitymode") {
            1 => AudioQualityMode::Medium,
            2 => AudioQualityMode::High,
            _ => AudioQualityMode::Dynamic,
        })
        .with_clipboard(if settings.flag("redirectclipboard") {
            ClipboardType::Enable
        } else {
            ClipboardType::Disable
        })
        .with_rdpdr(!drives.is_empty() || printers || ports || smart_cards)
        .with_drive_redirection(drives)
        .with_printers(printers)
        .with_ports(ports)
        .with_smartcard(smart_cards)
        .with_webauthn(settings.flag("redirectwebauthn"))
        .with_webauthn_parent_hwnd(start.window.0 as isize);
    if !settings.flag("use h264") {
        builder = builder.with_h264_decoder(None);
    }
    if settings.flag("remote guard") {
        builder = builder.with_remote_guard_mode(RemoteGuardMode::Negotiate);
    }
    if let Some(vm_id) = settings.vmconnect_id() {
        let mode = if settings.flag("vmconnect basic") {
            VmConnectMode::Basic
        } else {
            VmConnectMode::Enhanced
        };
        builder = builder.with_vmconnect_mode(vm_id, mode);
    }
    let camera_spec = settings.cameras_to_redirect();
    if !camera_spec.is_empty() {
        let mut cameras = CameraConfig::default();
        cameras.apply_rdp_value(camera_spec);
        builder = builder.with_cameras(cameras);
    }
    if let Some(layout) = start.monitors.clone() {
        builder = builder.with_monitor_layout(layout);
    }
    if !start.server.domain.is_empty() {
        builder = builder.with_domain(&start.server.domain);
    }
    if settings.flag("bitmapcachepersistenable") && !start.public {
        builder = builder.with_egfx_persistent_cache(Some(local_directory().join("bitmap-cache")));
    }
    if !settings.text("loadbalanceinfo").is_empty() {
        builder = builder.with_load_balance_info(settings.text("loadbalanceinfo"));
    }
    if !settings.text("alternate shell").is_empty() {
        builder = builder
            .with_alternate_shell(settings.text("alternate shell"))
            .with_work_dir(settings.text("shell working directory"));
    }
    if let Some((address, login)) = start.gateway {
        builder = builder
            .with_transport(TransportKind::Gateway {
                endpoint: address.to_string(),
                prefer_direct: false,
            })
            .with_gateway_username(login.full_user())
            .with_gateway_password(&login.password);
    }
    builder.build()
}

/// The layout to announce. Its low word is the input language, its high word the physical layout,
/// which is the one that matters unless it is a variant (`0xF...`) only this computer can resolve.
fn keyboard_layout(handle: u32) -> u32 {
    match handle >> 16 {
        0 | 0xF000.. => handle & 0xFFFF,
        device => device,
    }
}

type Devices = (
    Option<WindowsRdpdrBackendFactory>,
    Option<LogicalDriveWatcher>,
);

fn devices(
    settings: &Settings,
    target: &Address,
    public: bool,
    input: &RdpInputSender,
) -> anyhow::Result<Devices> {
    let drives = DriveRedirection::parse(settings.text("drivestoredirect"));
    let printers = settings.flag("redirectprinters");
    let ports = settings.flag("redirectcomports");
    let smart_cards = settings.flag("redirectsmartcards");
    if drives.is_empty() && !printers && !ports && !smart_cards {
        return Ok((None, None));
    }
    let mut factory =
        WindowsRdpdrBackendFactory::from_drives(Vec::new())?.with_smartcard(smart_cards);
    if printers {
        let mut redirection = WindowsPrinterRedirection::new(WindowsPrinterSelection::All);
        if !public {
            // Printer settings describe one server's queue, so every server gets its own folder.
            let name = rdp_rust_core::trust::fingerprint(
                target.to_string().to_ascii_lowercase().as_bytes(),
            );
            let folder = local_directory().join("printers").join(&name[..16]);
            redirection =
                redirection.with_cache_store(Arc::new(FileRdpdrPrinterCacheStore::new(folder)));
        }
        factory = factory.with_printer_redirection(redirection);
    }
    if ports {
        factory = factory.with_port_redirection(WindowsPortRedirection {
            serial: PortSelection::All,
            parallel: PortSelection::All,
        });
    }
    let mut watcher = None;
    if !drives.is_empty() {
        let selection =
            LogicalDriveSelection::from_letters(drives.redirects_all(), drives.letters());
        factory = factory
            .with_logical_drives(selection.clone())?
            .with_dynamic_drives(drives.redirects_dynamic());
        if drives.redirects_dynamic() {
            let input = input.clone();
            watcher = LogicalDriveWatcher::spawn(selection, move |change| {
                announce_drive(&input, change)
            })
            .inspect_err(
                |error| tracing::warn!(%error, "Drives connected later will not be redirected"),
            )
            .ok();
        }
    }
    Ok((Some(factory), watcher))
}

/// Returns `false` when the change should be reported again later.
fn announce_drive(input: &RdpInputSender, change: LogicalDriveChange) -> bool {
    let event = match change {
        LogicalDriveChange::Arrived(drive) => RdpInputEvent::AddRdpdrDrive {
            device_id: drive.device_id(),
            name: drive.display_name(),
        },
        LogicalDriveChange::Removed(drive) => RdpInputEvent::RemoveRdpdrDrive {
            device_id: drive.device_id(),
        },
    };
    !matches!(input.try_send(event), Err(TrySendError::Full(_)))
}

#[derive(Debug)]
struct ClipboardSender(RdpInputSender);

impl ClipboardMessageProxy for ClipboardSender {
    fn send_clipboard_message(&self, message: ClipboardMessage) {
        // This fails only when the session has ended, and then there is nothing to share with.
        let _ = self.0.send_clipboard(message);
    }
}

/// Whether the computer answers without the gateway.
pub fn answers_directly(target: &Address) -> bool {
    const LIMIT: Duration = Duration::from_millis(1500);
    let Ok(addresses) = (target.host.as_str(), target.port.unwrap_or(3389)).to_socket_addrs()
    else {
        return false;
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    for address in addresses {
        let sender = sender.clone();
        std::thread::spawn(move || {
            if std::net::TcpStream::connect_timeout(&address, LIMIT).is_ok() {
                let _ = sender.send(());
            }
        });
    }
    drop(sender);
    receiver.recv().is_ok()
}

pub struct Failure {
    /// The login that was refused, when that is what went wrong.
    pub refused: Option<Kind>,
    pub text: String,
}

/// Explains a failed connection attempt.
pub fn explain(error: &ConnectorError, through_gateway: bool) -> Failure {
    let mut refused = match error.kind() {
        ConnectorErrorKind::AccessDenied => Some(Kind::Computer),
        ConnectorErrorKind::Credssp(error)
            if is_logon_failure(error.nstatus.as_ref().map(|code| code.0)) =>
        {
            Some(Kind::Computer)
        }
        _ => None,
    };
    // The report repeats the same words on several levels; keep each once.
    let mut lines = vec![error.to_string()];
    let mut source = std::error::Error::source(error);
    while let Some(error) = source {
        if let Some(error) = error.downcast_ref::<ironrdp_error::Error<GwErrorKind>>()
            && matches!(error.kind(), GwErrorKind::HttpStatus(401))
        {
            refused = Some(Kind::Gateway);
        }
        let line = error.to_string();
        if !lines.iter().any(|known| known.contains(&line)) {
            lines.push(line);
        }
        source = error.source();
    }
    // Some only say where it happened, which is in the log. The last line says what happened.
    let last = lines.pop();
    lines.retain(|line| !says_only_where(line));
    lines.extend(last);
    let lines: Vec<_> = lines
        .iter()
        .map(
            |line| match line.contains("without sending TLS close_notify") {
                true => "The other side closed the connection.",
                false => crate::dialog::without_code(line),
            },
        )
        .collect();
    let advice = match refused {
        Some(Kind::Gateway) => "The gateway refused the user name or password.",
        Some(Kind::Computer) => "The computer refused the user name or password.",
        None if through_gateway => "The connection through the gateway failed.",
        None => "The connection failed.",
    };
    Failure {
        refused,
        text: format!("{advice}\n\n{}", lines.join("\n")),
    }
}

fn says_only_where(line: &str) -> bool {
    ["custom error", "] custom", "connection error"]
        .iter()
        .any(|end| line.ends_with(end))
}

/// Codes that another user name or password can fix.
fn is_logon_failure(status: Option<u32>) -> bool {
    matches!(
        status,
        Some(
            0xC000_0064 // STATUS_NO_SUCH_USER
            | 0xC000_006A // STATUS_WRONG_PASSWORD
            | 0xC000_006D // STATUS_LOGON_FAILURE
        )
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_leave_out_where_they_happened() {
        assert!(says_only_where("[GW connect] custom error"));
        assert!(says_only_where("[send rdg authentication request] custom"));
        assert!(says_only_where("connection error"));
        assert!(!says_only_where(
            "An existing connection was forcibly closed by the remote host."
        ));
    }

    #[test]
    fn display_sizes_fit_the_display_control_channel() {
        assert_eq!(
            Display::new(1921, 1080, 144),
            Display {
                width: 1920,
                height: 1080,
                scale: 150
            }
        );
        assert_eq!(
            Display::new(1, 1, 96),
            Display {
                width: 200,
                height: 200,
                scale: 100
            }
        );
        assert_eq!(
            Display::new(20000, 20000, 9600),
            Display {
                width: 8192,
                height: 8192,
                scale: 500
            }
        );
    }

    #[test]
    fn keyboard_layouts_prefer_the_physical_one() {
        assert_eq!(keyboard_layout(0x0409_0409), 0x0409);
        assert_eq!(keyboard_layout(0x0407_0409), 0x0407);
        assert_eq!(keyboard_layout(0xF001_0409), 0x0409);
        assert_eq!(keyboard_layout(0x0000_0413), 0x0413);
    }
}
