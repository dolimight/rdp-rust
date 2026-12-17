//! An RDP server on this computer for trying the client without a real one.
//!
//! It shows a test pattern with a one-pixel frame, marks where the pointer is, adds a square for
//! every key press, follows size changes, and prints all input it gets.
//!
//! `test-server [--port <n>] [--drop-after <seconds>] [--gateway <port>]
//! [--bound-gateway <port>]`. With `--drop-after` every
//! connection breaks off without a reason after that time, up to three times. With `--gateway` there
//! is also an RD Gateway that leads to this server whatever computer is asked for. The login is
//! `user` / `pass` for both. `--bound-gateway` takes any login with NTLM, but like a real gateway it
//! hangs up unless the login is bound to the TLS connection. `APPROVAL_SECONDS` makes gateways wait that
//! long before they let someone through.

mod gateway;
mod ntlm;

use std::net::SocketAddr;
use std::num::{NonZeroU16, NonZeroUsize};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use base64::Engine as _;
use ironrdp_connector::DesktopSize;
use ironrdp_displaycontrol::pdu::DisplayControlMonitorLayout;
use ironrdp_server::{
    BitmapUpdate, Credentials, DisplayContext, DisplayUpdate, KeyboardEvent, MouseEvent, PixelFormat, RGBAPointer,
    RdpServer, RdpServerDisplay, RdpServerDisplayUpdates, RdpServerInputHandler, ServerAutoReconnect, ServerResult,
    TlsIdentityCtx,
};

#[derive(Default)]
struct State {
    size: (u16, u16),
    pointer: (u16, u16),
    keys: u32,
    buttons: u32,
    /// Counts changes, so that the display knows when to draw.
    version: u64,
    ignored_first_resize: bool,
    drops_left: u32,
    drop_after: Option<Duration>,
}

#[derive(Clone)]
struct Shared(Arc<Mutex<State>>);

impl Shared {
    fn change(&self, change: impl FnOnce(&mut State)) {
        let mut state = self.0.lock().unwrap();
        change(&mut state);
        state.version += 1;
    }
}

impl RdpServerInputHandler for Shared {
    fn keyboard(&mut self, event: KeyboardEvent) {
        println!("key {event:?}");
        if matches!(event, KeyboardEvent::Pressed { .. }) {
            self.change(|state| state.keys += 1);
        }
    }

    fn mouse(&mut self, event: MouseEvent) {
        println!("mouse {event:?}");
        match event {
            MouseEvent::Move { x, y } => self.change(|state| state.pointer = (x, y)),
            _ => self.change(|state| state.buttons += 1),
        }
    }
}

#[async_trait::async_trait]
impl RdpServerDisplay for Shared {
    async fn size(&mut self) -> DesktopSize {
        let (width, height) = self.0.lock().unwrap().size;
        DesktopSize { width, height }
    }

    async fn request_initial_size(&mut self, client: DesktopSize) -> DesktopSize {
        println!("connected at {}x{}", client.width, client.height);
        self.change(|state| state.size = (client.width, client.height));
        client
    }

    async fn updates(&mut self, _: DisplayContext) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        let size = self.0.lock().unwrap().size;
        Ok(Box::new(Updates { shared: self.clone(), size, shown: None, pointer_sent: false, since: Instant::now() }))
    }

    fn request_layout(&mut self, layout: DisplayControlMonitorLayout) {
        // Exercise local scaling when a server advertises Display Control but ignores requests.
        let ignore_first = std::env::var_os("RDP_TEST_IGNORE_FIRST_RESIZE").is_some()
            && !std::mem::replace(&mut self.0.lock().unwrap().ignored_first_resize, true);
        if ignore_first || std::env::var_os("RDP_TEST_IGNORE_RESIZE").is_some() {
            println!("ignored display resize");
            return;
        }
        let Some(monitor) = layout.monitors().first() else { return };
        let (width, height) = monitor.dimensions();
        println!("resize to {width}x{height}, scale {:?}", monitor.desktop_scale_factor());
        self.change(|state| state.size = (width as u16, height as u16));
    }
}

struct Updates {
    shared: Shared,
    size: (u16, u16),
    shown: Option<u64>,
    pointer_sent: bool,
    since: Instant,
}

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Updates {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        loop {
            {
                let mut state = self.shared.0.lock().unwrap();
                if state.drops_left > 0 && state.drop_after.is_some_and(|limit| self.since.elapsed() > limit) {
                    state.drops_left -= 1;
                    println!("dropping the connection");
                    return Ok(None);
                }
                if state.size != self.size {
                    self.size = state.size;
                    let (width, height) = state.size;
                    return Ok(Some(DisplayUpdate::Resize(DesktopSize { width, height })));
                }
                if !self.pointer_sent && self.shown.is_some() {
                    self.pointer_sent = true;
                    return Ok(Some(DisplayUpdate::RGBAPointer(pointer())));
                }
                if self.shown != Some(state.version) {
                    self.shown = Some(state.version);
                    return Ok(Some(DisplayUpdate::Bitmap(picture(&state))));
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

fn picture(state: &State) -> BitmapUpdate {
    let (width, height) = (usize::from(state.size.0), usize::from(state.size.1));
    let pointer = (usize::from(state.pointer.0), usize::from(state.pointer.1));
    let mut data = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let edge = x == 0 || y == 0 || x == width - 1 || y == height - 1;
            let (blue, green, red) = if edge {
                (0, 0, 255)
            } else if x == pointer.0 || y == pointer.1 {
                (0, 255, 255)
            } else if (40..60).contains(&y) && x >= 40 && (x - 40) / 30 < state.keys as usize && (x - 40) % 30 < 20 {
                (0, 255, 0)
            } else if (80..100).contains(&y) && x >= 40 && (x - 40) / 30 < state.buttons as usize && (x - 40) % 30 < 20 {
                (255, 0, 255)
            } else if y * 4 > height * 3 {
                // Solid bars: white, red, green, blue.
                [(255, 255, 255), (0, 0, 255), (0, 255, 0), (255, 0, 0)][x * 4 / width]
            } else {
                ((x * 255 / width) as u8, (y * 255 / height) as u8, 64)
            };
            data.extend([blue, green, red, 255]);
        }
    }
    BitmapUpdate {
        x: 0,
        y: 0,
        width: NonZeroU16::new(state.size.0).unwrap(),
        height: NonZeroU16::new(state.size.1).unwrap(),
        format: PixelFormat::BgrA32,
        data: data.into(),
        stride: NonZeroUsize::new(width * 4).unwrap(),
    }
}

/// A ring with its hot spot in the middle.
fn pointer() -> RGBAPointer {
    let mut data = Vec::new();
    for y in 0..32i32 {
        for x in 0..32i32 {
            let distance = (x - 16).pow(2) + (y - 16).pow(2);
            data.extend(if (100..=225).contains(&distance) { [255u8, 128, 0, 255] } else { [0; 4] });
        }
    }
    RGBAPointer { cache_index: 0, width: 32, height: 32, hot_x: 16, hot_y: 16, data }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_max_level(tracing_subscriber::filter::LevelFilter::WARN).init();
    let (mut port, mut drop_after, mut gateways) = (3390u16, None, Vec::new());
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let value = arguments.next().with_context(|| format!("{argument} needs a value"))?;
        match argument.as_str() {
            "--port" => port = value.parse()?,
            "--drop-after" => drop_after = Some(Duration::from_secs(value.parse()?)),
            "--gateway" => gateways.push((value.parse()?, false)),
            "--bound-gateway" => gateways.push((value.parse()?, true)),
            _ => anyhow::bail!("unknown argument {argument}"),
        }
    }
    let folder = std::env::temp_dir().join("rdp-rust-test-server");
    let identity = identity(&folder)?;
    for (gateway_port, bound) in gateways {
        let certificate = bound.then(|| certificate(&folder)).transpose()?;
        let run = gateway::run(gateway_port, identity.make_acceptor()?, SocketAddr::from(([127, 0, 0, 1], port)), certificate);
        tokio::spawn(async move { run.await.expect("the gateway stopped") });
    }
    let shared = Shared(Arc::new(Mutex::new(State { size: (1280, 800), drops_left: 3, drop_after, ..Default::default() })));
    let mut server = RdpServer::builder()
        .with_addr(SocketAddr::from(([127, 0, 0, 1], port)))
        .with_hybrid(identity.make_acceptor()?, identity.pub_key.clone())
        .with_input_handler(shared.clone())
        .with_display_handler(shared)
        .with_auto_reconnect_cookie(Some(ServerAutoReconnect { logon_id: 1, random_bits: [7; 16] }))
        .build();
    server.set_credentials(Some(Credentials { username: "user".into(), password: "pass".into(), domain: None }));
    println!("listening on 127.0.0.1:{port}");
    Ok(server.run().await?)
}

fn certificate(folder: &Path) -> anyhow::Result<Vec<u8>> {
    let text = std::fs::read_to_string(folder.join("cert.pem"))?;
    let encoded: String = text.lines().filter(|line| !line.starts_with("-----")).collect();
    Ok(base64::engine::general_purpose::STANDARD.decode(encoded)?)
}

/// A self-signed certificate that stays the same between runs. Delete the folder for a new one.
fn identity(folder: &Path) -> anyhow::Result<TlsIdentityCtx> {
    let (certificate, key) = (folder.join("cert.pem"), folder.join("key.pem"));
    if !certificate.exists() {
        std::fs::create_dir_all(folder)?;
        let made = rcgen::generate_simple_self_signed(vec!["rdp-rust-test".to_owned()])?;
        std::fs::write(&certificate, made.cert.pem())?;
        std::fs::write(&key, made.signing_key.serialize_pem())?;
    }
    Ok(TlsIdentityCtx::init_from_paths(&certificate, &key)?)
}
