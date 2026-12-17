//! The connection window: choose a computer, change settings, and start a session.
//!
//! Every session runs in a process of its own, so this window only writes a connection file and
//! starts the program again with it.

use crate::motion::Reveal as _;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gpui::{
    AnyElement, App, AppContext as _, AssetSource, Bounds, Context, Entity,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, WindowBounds,
    WindowOptions, div, prelude::FluentBuilder as _, px, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::searchable_list::SearchableListItem;
use gpui_component::select::{Select, SelectEvent, SelectState};
use gpui_component::switch::Switch;
use gpui_component::tab::{Tab, TabBar};
use gpui_component::{
    ActiveTheme as _, Disableable as _, IndexPath, Root, Sizable as _, h_flex, v_flex,
};
use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use rdp_rust_core::address::Address;
use rdp_rust_core::settings::Settings;
use windows::Win32::Foundation::HWND;

use crate::win;

gpui_kit_assets::icon_assets!(
    DialogIcons,
    [CircleX, Info, KeyRound, Shield, TriangleAlert]
);

/// The least width of a button, so that the buttons in a row are equally wide.
pub const BUTTON_WIDTH: f32 = 108.;
/// The height of a large input, for the button next to it. A large button is lower.
const LARGE_INPUT: f32 = 44.;
/// The space around the content.
const MARGIN: f32 = 20.;

/// The icons of the dialogs and of GPUI's components.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        match DialogIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => gpui_kit_assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok([DialogIcons.list(path)?, gpui_kit_assets::Assets.list(path)?].concat())
    }
}

/// The title bar of the connection window and of the dialogs. It looks like the one of a session.
pub mod title {
    use std::sync::{Arc, OnceLock};

    use gpui::{Hsla, Image, ImageFormat, Role, WindowControlArea, img, rgb};
    use gpui_component::TitleBar;

    use super::*;
    use crate::paint::{self, Glyph};
    use crate::titlebar::{BUTTON, GLYPH_SIZE, HEIGHT, LOGO, LOGO_LEFT, TITLE_LEFT, TITLE_SIZE};

    pub fn window_options() -> WindowOptions {
        let mut options = TitleBar::window_options();
        if let Some(bar) = &mut options.titlebar {
            // What the taskbar shows.
            bar.title = Some("RDP Rust".into());
        }
        options
    }

    pub fn bar(buttons: bool, window: &Window, cx: &App) -> impl IntoElement + use<> {
        static LOGO_IMAGE: OnceLock<Arc<Image>> = OnceLock::new();
        let logo = LOGO_IMAGE.get_or_init(|| {
            let picture = include_bytes!("../../../assets/rdp-rust.svg").to_vec();
            Arc::new(Image::from_bytes(ImageFormat::Svg, picture))
        });
        let color = match window.is_window_active() {
            true => cx.theme().foreground,
            false => cx.theme().muted_foreground,
        };
        h_flex()
            .h(px(HEIGHT as f32))
            .flex_none()
            .text_color(color)
            .child(
                h_flex()
                    .id("title")
                    .window_control_area(WindowControlArea::Drag)
                    .flex_1()
                    .h_full()
                    .pl(px(LOGO_LEFT))
                    .gap(px(TITLE_LEFT - LOGO_LEFT - LOGO))
                    .text_size(px(TITLE_SIZE))
                    .child(img(logo.clone()).size(px(LOGO)))
                    .child("RDP Rust"),
            )
            .when(buttons, |bar| {
                let (zoom, zoom_label) = match window.is_maximized() {
                    true => (Glyph::Restore, "Restore"),
                    false => (Glyph::Maximize, "Maximize"),
                };
                bar.child(button(
                    WindowControlArea::Min,
                    Glyph::Minimize,
                    "Minimize",
                    cx,
                ))
                .child(button(WindowControlArea::Max, zoom, zoom_label, cx))
                .child(button(
                    WindowControlArea::Close,
                    Glyph::Close,
                    "Close",
                    cx,
                ))
            })
    }

    /// Windows does what the button is for, because it knows what the area means.
    fn button(
        area: WindowControlArea,
        glyph: Glyph,
        label: &'static str,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let theme = paint::Theme::current();
        let (fill, color): (Hsla, Hsla) = match glyph {
            Glyph::Close => (rgb(paint::DANGER).into(), rgb(paint::WHITE).into()),
            _ => (rgb(theme.hover).into(), cx.theme().foreground),
        };
        h_flex()
            .id(label)
            .role(Role::Button)
            .aria_label(label)
            .window_control_area(area)
            .w(px(BUTTON as f32))
            .h_full()
            .justify_center()
            .font_family(icon_font(cx))
            .text_size(px(GLYPH_SIZE))
            .hover(move |style| style.bg(fill).text_color(color))
            .child(String::from_utf16_lossy(&[glyph as u16]))
    }

    /// Windows 11 has a newer icon font with the same symbols.
    fn icon_font(cx: &App) -> &'static str {
        static FONT: OnceLock<&str> = OnceLock::new();
        FONT.get_or_init(|| {
            let fonts = cx.text_system().all_font_names();
            match fonts.iter().any(|name| name == "Segoe Fluent Icons") {
                true => "Segoe Fluent Icons",
                false => "Segoe MDL2 Assets",
            }
        })
    }
}

/// A control and the key it changes.
enum Control {
    Switch {
        key: &'static str,
        label: &'static str,
        inverted: bool,
    },
    Choice {
        key: &'static str,
        label: &'static str,
        options: &'static [(i64, &'static str)],
    },
    Text {
        key: &'static str,
        label: &'static str,
        hint: &'static str,
    },
    /// The keys for the width and the height of the desktop.
    Size {
        keys: [&'static str; 2],
        label: &'static str,
        hint: &'static str,
    },
    Heading(&'static str),
}

const fn switch(key: &'static str, label: &'static str) -> Control {
    Control::Switch {
        key,
        label,
        inverted: false,
    }
}

/// For keys that say what to leave out.
const fn inverted(key: &'static str, label: &'static str) -> Control {
    Control::Switch {
        key,
        label,
        inverted: true,
    }
}

const PAGES: &[(&str, &[Control])] = &[
    (
        "General",
        &[
            Control::Text {
                key: "username",
                label: "User name",
                hint: r"DOMAIN\user",
            },
            switch("prompt for credentials", "Always ask for the password"),
        ],
    ),
    (
        "Gateway",
        &[
            Control::Choice {
                key: "gatewayusagemethod",
                label: "Use the gateway",
                options: &[
                    (0, "Never"),
                    (2, "When there is no direct route"),
                    (1, "Always"),
                ],
            },
            Control::Text {
                key: "gatewayhostname",
                label: "Gateway",
                hint: "gateway.example.com",
            },
            switch(
                "promptcredentialonce",
                "Sign in to the gateway with the computer's login",
            ),
        ],
    ),
    (
        "Display",
        &[
            Control::Choice {
                key: "screen mode id",
                label: "Show as",
                options: &[(2, "Full screen"), (1, "Window")],
            },
            Control::Size {
                keys: ["desktopwidth", "desktopheight"],
                label: "Width and height",
                hint: "Automatic",
            },
            switch(
                "dynamic resolution",
                "Match the remote desktop to the window",
            ),
            switch("smart sizing", "Stretch a smaller desktop to the window"),
            switch(
                "displayconnectionbar",
                "Show the connection bar in full screen",
            ),
        ],
    ),
    (
        "Devices",
        &[
            Control::Choice {
                key: "audiomode",
                label: "Play sound",
                options: &[
                    (0, "On this computer"),
                    (1, "On the remote computer"),
                    (2, "Nowhere"),
                ],
            },
            Control::Choice {
                key: "keyboardhook",
                label: "Windows keys go to",
                options: &[
                    (2, "The remote computer in full screen"),
                    (1, "The remote computer"),
                    (0, "This computer"),
                ],
            },
            Control::Text {
                key: "drivestoredirect",
                label: "Drives",
                hint: r"None. Use * for all, or C:\;D:\;",
            },
            Control::Heading("Available in the session"),
            switch("redirectclipboard", "Clipboard"),
            switch("redirectprinters", "Printers"),
            switch("redirectsmartcards", "Smart cards"),
            switch("redirectwebauthn", "Security keys and Windows Hello"),
            switch("redirectcomports", "Ports"),
            switch("audiocapturemode", "Microphone"),
        ],
    ),
    (
        "Experience",
        &[
            Control::Heading("Appearance"),
            inverted("disable wallpaper", "Desktop background"),
            switch("allow font smoothing", "Font smoothing"),
            inverted("disable full window drag", "Window contents while dragging"),
            inverted("disable menu anims", "Menu and window animation"),
            inverted("disable themes", "Visual styles"),
            Control::Heading("Connection"),
            switch("compression", "Compression"),
            switch(
                "bitmapcachepersistenable",
                "Keep pictures on disk between sessions",
            ),
            switch(
                "autoreconnection enabled",
                "Reconnect when the connection is lost",
            ),
        ],
    ),
    (
        "Security",
        &[
            Control::Choice {
                key: "authentication level",
                label: "Unknown certificate",
                options: &[(2, "Ask"), (1, "Don't connect")],
            },
            switch("enablecredsspsupport", "Sign in before connecting (NLA)"),
            switch("administrative session", "Administrative session"),
            switch(
                "restricted admin",
                "Restricted Admin: don't send the password to the computer",
            ),
        ],
    ),
];

#[derive(Clone)]
struct Choice {
    value: i64,
    title: &'static str,
}

impl SearchableListItem for Choice {
    type Value = i64;

    fn title(&self) -> SharedString {
        self.title.into()
    }

    fn value(&self) -> &i64 {
        &self.value
    }
}

/// What a control shows for a value. 4 is how mstsc writes "no gateway" into a file without one.
fn shown(key: &str, value: i64) -> i64 {
    match (key, value) {
        ("gatewayusagemethod", 4) => 0,
        _ => value,
    }
}

struct Launcher {
    updates: crate::updates::Updates,
    settings: Settings,
    /// The settings as they are in `file`.
    saved: Vec<u8>,
    /// Where "Save" writes.
    file: Option<PathBuf>,
    recent: Vec<String>,
    page: usize,
    problem: Option<SharedString>,
    computer: Entity<InputState>,
    texts: HashMap<&'static str, Entity<InputState>>,
    choices: HashMap<&'static str, Entity<SelectState<Vec<Choice>>>>,
    subscriptions: Vec<Subscription>,
}

/// Shows the window and returns when it is closed.
pub fn run(settings: Settings, file: Option<PathBuf>, leader: Option<std::fs::File>) {
    gpui_platform::application()
        .with_assets(Icons)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            let bounds = Bounds::centered(None, size(px(600.), px(600.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(520.), px(420.))),
                ..title::window_options()
            };
            let opened = cx.open_window(options, |window, cx| {
                gpui_component::Theme::sync_system_appearance(Some(window), cx);
                if let Ok(RawWindowHandle::Win32(handle)) =
                    window.window_handle().map(|handle| handle.as_raw())
                {
                    win::set_taskbar_icon(HWND(handle.hwnd.get() as _));
                }
                let launcher = cx.new(|cx| Launcher::new(settings, file, leader, window, cx));
                cx.new(|cx| Root::new(launcher, window, cx))
            });
            cx.spawn(async move |cx| {
                if let Err(error) = opened.await {
                    tracing::error!(%error, "Unable to open the connection window");
                    crate::dialog::show_error(
                        None,
                        "The connection window could not be opened.",
                        &crate::dialog::explain(&error.into()),
                    );
                    let _ = cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}

impl Launcher {
    fn new(
        settings: Settings,
        file: Option<PathBuf>,
        leader: Option<std::fs::File>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if leader.is_some() {
            cx.spawn(async move |launcher, cx| {
                let mut ms = 1000;
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(ms))
                        .await;
                    if launcher
                        .update(cx, |this, cx| {
                            if this.updates.tick() {
                                cx.notify();
                            }
                            ms = if this.updates.busy() { 125 } else { 1000 };
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        let mut launcher = Self {
            updates: crate::updates::Updates::new(leader),
            saved: settings.file.to_bytes(),
            settings,
            file,
            recent: load_recent(),
            page: 0,
            problem: None,
            computer: cx.new(|cx| InputState::new(window, cx)),
            texts: HashMap::new(),
            choices: HashMap::new(),
            subscriptions: Vec::new(),
        };
        launcher.fill(window, cx);
        launcher
            .computer
            .update(cx, |input, cx| input.focus(window, cx));
        launcher
    }

    /// Makes the controls show the current settings.
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.subscriptions.clear();
        let address = self.settings.text("full address").to_owned();
        self.computer = self.text_input(
            "full address",
            address,
            "Computer name or address",
            false,
            window,
            cx,
        );
        for control in PAGES.iter().flat_map(|(_, controls)| *controls) {
            match *control {
                Control::Text { key, hint, .. } => {
                    let value = self.settings.text(key).to_owned();
                    let input = self.text_input(key, value, hint, false, window, cx);
                    self.texts.insert(key, input);
                }
                Control::Size { keys, hint, .. } => {
                    for key in keys {
                        let value = match self.settings.int(key) {
                            0 => String::new(),
                            value => value.to_string(),
                        };
                        let input = self.text_input(key, value, hint, true, window, cx);
                        self.texts.insert(key, input);
                    }
                }
                Control::Choice { key, options, .. } => {
                    let current = shown(key, self.settings.int(key));
                    let items: Vec<_> = options
                        .iter()
                        .map(|&(value, title)| Choice { value, title })
                        .collect();
                    let selected = items
                        .iter()
                        .position(|item| item.value == current)
                        .map(IndexPath::new);
                    let state = cx.new(|cx| SelectState::new(items, selected, window, cx));
                    self.subscriptions.push(cx.subscribe(
                        &state,
                        move |launcher, _, event: &SelectEvent<Vec<Choice>>, cx| {
                            let SelectEvent::Confirm(value) = event;
                            if let Some(value) = value {
                                launcher.settings.set_int(key, *value);
                                launcher.problem = None;
                                cx.notify();
                            }
                        },
                    ));
                    self.choices.insert(key, state);
                }
                Control::Switch { .. } | Control::Heading(_) => {}
            }
        }
        cx.notify();
    }

    fn text_input(
        &mut self,
        key: &'static str,
        value: String,
        hint: &'static str,
        number: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .default_value(value)
        });
        self.subscriptions.push(cx.subscribe_in(
            &input,
            window,
            move |launcher, input, event, window, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value();
                    let text = text.trim();
                    if number {
                        launcher.settings.set_int(key, text.parse().unwrap_or(0));
                    } else {
                        launcher.settings.set_text(key, text);
                    }
                    launcher.problem = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => launcher.connect(window, cx),
                _ => {}
            },
        ));
        input
    }

    fn updates_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let u = &self.updates;
        let disabled = u.busy() || u.ready || u.leader.is_none();
        let back = Button::new("update-back")
            .label(if u.ready { "Later" } else { "Back" })
            .on_click(cx.listener(|this, _, _, cx| {
                this.updates.visible = false;
                cx.notify();
            }));
        let action = if u.ready {
            Button::new("install-update")
                .primary()
                .label("Restart and update")
                .on_click(cx.listener(|this, _, window, cx| {
                    if this
                        .updates
                        .restart(this.settings.file.to_bytes() != this.saved)
                    {
                        window.remove_window()
                    } else {
                        cx.notify()
                    }
                }))
        } else if u.available.is_some() {
            Button::new("download-update")
                .primary()
                .label("Download")
                .disabled(disabled)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.updates.download();
                    cx.notify();
                }))
        } else {
            Button::new("check-updates")
                .primary()
                .label("Check now")
                .disabled(disabled)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.updates.check();
                    cx.notify();
                }))
        };
        let mut panel = v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground);
        let options = v_flex()
            .gap_3()
            .child(
                Switch::new("nightly")
                    .label("Use Nightly preview releases")
                    .checked(u.prefs.nightly)
                    .disabled(disabled)
                    .on_change(cx.listener(|this, value: &bool, _, cx| {
                        let mut p = this.updates.prefs;
                        p.nightly = *value;
                        this.updates.configure(p);
                        cx.notify();
                    })),
            )
            .child(
                Switch::new("auto-download")
                    .label("Download updates automatically")
                    .checked(u.prefs.automatic)
                    .disabled(disabled)
                    .on_change(cx.listener(|this, value: &bool, _, cx| {
                        let mut p = this.updates.prefs;
                        p.automatic = *value;
                        this.updates.configure(p);
                        cx.notify();
                    })),
            );
        let mut body = v_flex()
            .id("update-scroll")
            .flex_1()
            .min_h_0()
            .gap_4()
            .child(div().text_xl().child("Updates"))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "RDP Rust {}   ·   {}",
                        crate::updates::VERSION,
                        if u.prefs.nightly { "Nightly" } else { "Stable" }
                    )),
            )
            .child(options)
            .child(div().text_sm().child(u.status.clone()))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Independent software, unaffiliated with Microsoft, the Rust Foundation or the Rust Project"))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Apache 2.0 · Third-party notices are in the installation folder"));
        if let Some(p) = u.progress {
            body = body.child(div().text_sm().child(format!("{p}%"))).child(
                div().h_1().w_full().bg(cx.theme().border).child(
                    div()
                        .h_full()
                        .w(gpui::relative(p as f32 / 100.))
                        .bg(cx.theme().primary),
                ),
            );
        }
        if !u.notes.is_empty() {
            body = body
                .child(heading("Release notes", cx))
                .child(div().text_sm().child(u.notes.clone()));
        }
        panel = panel.child(
            v_flex()
                .flex_1()
                .min_h_0()
                .p(px(MARGIN))
                .gap_4()
                .child(body.overflow_y_scrollbar())
                .child(h_flex().gap_2().justify_end().child(back).child(action)),
        );
        panel.reveal("updates-in", 5., 170)
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.start_session() {
            Ok(()) => window.remove_window(),
            Err(error) => {
                self.problem = Some(crate::dialog::explain(&error).into());
                cx.notify();
            }
        }
    }

    fn start_session(&mut self) -> anyhow::Result<()> {
        use anyhow::Context as _;

        let address = self.settings.text("full address").to_owned();
        anyhow::ensure!(
            !address.is_empty(),
            "Enter the name or address of a computer."
        );
        anyhow::ensure!(
            self.settings.target().is_some(),
            "\"{address}\" is not a computer name or address."
        );
        for (key, name) in [("desktopwidth", "width"), ("desktopheight", "height")] {
            let value = self.settings.int(key);
            if value != 0 && !(200..=8192).contains(&value) {
                self.show_page_of(key);
            }
            anyhow::ensure!(
                value == 0 || (200..=8192).contains(&value),
                "The {name} must be from 200 to 8192."
            );
        }
        let gateway = self.settings.text("gatewayhostname").to_owned();
        if self.uses_gateway() && Address::parse(&gateway).is_none() {
            self.show_page_of("gatewayhostname");
            anyhow::ensure!(!gateway.is_empty(), "Enter the name of the gateway.");
            anyhow::bail!("\"{gateway}\" is not a gateway name.");
        }
        let path = default_file();
        std::fs::write(&path, self.settings.file.to_bytes())
            .with_context(|| format!("{} cannot be written", path.display()))?;
        std::process::Command::new(std::env::current_exe()?)
            .arg(&path)
            .spawn()
            .context("The session did not start")?;

        self.recent
            .retain(|known| !known.eq_ignore_ascii_case(&address));
        self.recent.insert(0, address);
        self.recent.truncate(10);
        if let Err(error) = std::fs::write(recent_file(), self.recent.join("\n")) {
            tracing::warn!(%error, "Unable to remember the computer");
        }
        Ok(())
    }

    fn uses_gateway(&self) -> bool {
        matches!(self.settings.int("gatewayusagemethod"), 1 | 2)
    }

    /// Opens the page with the control for `key`, to show what a problem is about.
    fn show_page_of(&mut self, key: &str) {
        let has_key = |control: &Control| match control {
            Control::Switch { key: own, .. }
            | Control::Choice { key: own, .. }
            | Control::Text { key: own, .. } => *own == key,
            Control::Size { keys, .. } => keys.contains(&key),
            Control::Heading(_) => false,
        };
        if let Some(page) = PAGES
            .iter()
            .position(|(_, controls)| controls.iter().any(has_key))
        {
            self.page = page;
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open a connection file".into()),
        });
        cx.spawn_in(window, async move |launcher, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = launcher.update_in(cx, |launcher, window, cx| {
                match crate::open(&path) {
                    Ok(settings) => {
                        launcher.saved = settings.file.to_bytes();
                        launcher.settings = settings;
                        launcher.file = Some(path);
                        launcher.problem = None;
                        launcher.fill(window, cx);
                    }
                    Err(error) => launcher.problem = Some(crate::dialog::explain(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, ask: bool, cx: &mut Context<Self>) {
        if let Some(path) = self.file.clone().filter(|_| !ask) {
            return self.write(path, cx);
        }
        let folder = self
            .file
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_owned);
        let folder = folder
            .unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()));
        let name = self
            .settings
            .target()
            .map_or_else(|| "connection".into(), |address| address.host);
        let chosen =
            cx.prompt_for_new_path(&folder, Some(&format!("{}.rdp", name.replace(':', "_"))));
        cx.spawn(async move |launcher, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let _ = launcher.update(cx, |launcher, cx| launcher.write(path, cx));
        })
        .detach();
    }

    fn write(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let bytes = self.settings.file.to_bytes();
        match std::fs::write(&path, &bytes) {
            Ok(()) => {
                self.file = Some(path);
                self.saved = bytes;
                self.problem = None;
            }
            Err(error) => {
                self.problem = Some({
                    let error = anyhow::Error::from(error)
                        .context(format!("{} cannot be written", path.display()));
                    crate::dialog::explain(&error).into()
                })
            }
        }
        cx.notify();
    }

    fn control(&self, control: &'static Control, cx: &mut Context<Self>) -> AnyElement {
        let labeled = |label: &'static str, field: AnyElement| {
            h_flex()
                .gap_4()
                .child(div().w(px(150.)).flex_none().text_sm().child(label))
                .child(div().flex_1().min_w_0().child(field))
                .into_any_element()
        };
        // Without a gateway, its settings do nothing.
        let disabled =
            |key| matches!(key, "gatewayhostname" | "promptcredentialonce") && !self.uses_gateway();
        match *control {
            Control::Switch {
                key,
                label,
                inverted,
            } => h_flex()
                .child(
                    Switch::new(key)
                        .label(label)
                        .disabled(disabled(key))
                        .checked(self.settings.flag(key) != inverted)
                        .on_change(cx.listener(move |launcher, on: &bool, _, cx| {
                            launcher.settings.set_int(key, i64::from(*on != inverted));
                            cx.notify();
                        })),
                )
                .into_any_element(),
            Control::Text { key, label, .. } => labeled(
                label,
                Input::new(&self.texts[key])
                    .disabled(disabled(key))
                    .into_any_element(),
            ),
            Control::Size {
                keys: [width, height],
                label,
                ..
            } => labeled(
                label,
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.texts[width])))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("×"),
                    )
                    .child(div().flex_1().child(Input::new(&self.texts[height])))
                    .into_any_element(),
            ),
            Control::Choice { key, label, .. } => labeled(
                label,
                Select::new(&self.choices[key])
                    .placeholder("As in the file")
                    .into_any_element(),
            ),
            Control::Heading(text) => heading(text, cx).into_any_element(),
        }
    }

    /// The controls of the open page, with more space where fields end and switches begin.
    fn controls(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (_, controls) = PAGES[self.page];
        let is_switch = |control: &Control| matches!(control, Control::Switch { .. });
        let mut previous: Option<&Control> = None;
        controls
            .iter()
            .map(|control| {
                let apart = match (previous.replace(control), control) {
                    (None, _) | (Some(Control::Heading(_)), _) => false,
                    (Some(_), Control::Heading(_)) => true,
                    (Some(previous), control) => !is_switch(previous) && is_switch(control),
                };
                div()
                    .when(apart, |row| row.pt_2())
                    .child(self.control(control, cx))
                    .into_any_element()
            })
            .collect()
    }

    fn recent_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (hover, ring) = (cx.theme().accent, cx.theme().ring);
        v_flex()
            .pt_2()
            .child(heading("Recent", cx).pb_1())
            .children(self.recent.iter().enumerate().map(|(index, address)| {
                let address = address.clone();
                h_flex()
                    .id(("recent", index))
                    .focusable()
                    .tab_index(0)
                    // The text is level with everything else, and the highlight reaches past it.
                    .mx(px(-8.))
                    .px(px(7.))
                    .h_8()
                    .flex_none()
                    .text_sm()
                    .rounded_md()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .focus_visible(move |style| style.border_color(ring))
                    .child(div().min_w_0().truncate().child(address.clone()))
                    .on_click(
                        cx.listener(move |launcher, event: &gpui::ClickEvent, window, cx| {
                            launcher.settings.set_text("full address", &address);
                            launcher.problem = None;
                            launcher.fill(window, cx);
                            if event.click_count() == 2 {
                                launcher.connect(window, cx);
                            }
                        }),
                    )
                    .reveal(("recent-in", index), 4., 155 + 15 * index.min(5) as u64)
            }))
    }
}

fn heading(text: &'static str, cx: &App) -> gpui::Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.updates.visible {
            return v_flex()
                .size_full()
                .bg(cx.theme().background)
                .child(title::bar(true, window, cx))
                .child(div().flex_1().min_h_0().child(self.updates_page(cx)));
        }
        let file = self
            .file
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let changed = self.settings.file.to_bytes() != self.saved;
        let connect = h_flex()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.computer).large()),
            )
            .child(
                Button::new("connect")
                    .primary()
                    .large()
                    .h(px(LARGE_INPUT))
                    .min_w(px(BUTTON_WIDTH))
                    .label("Connect")
                    .on_click(cx.listener(|launcher, _, window, cx| launcher.connect(window, cx))),
            );
        let problem = self.problem.clone().map(|problem| {
            div()
                .text_sm()
                .text_color(cx.theme().danger)
                .child(problem)
                .reveal("problem-in", 3., 130)
        });
        let tabs = TabBar::new("pages")
            .underline()
            .selected_index(self.page)
            .on_click(cx.listener(|launcher, page: &usize, _, cx| {
                launcher.page = *page;
                cx.notify();
            }))
            .children(PAGES.iter().map(|(title, _)| Tab::new().label(*title)));
        // As wide as the window, so that the scroll bar is at its edge and the outlines of focused
        // fields are not cut off.
        let page = div().flex_1().min_h_0().mx(px(-MARGIN)).child(
            v_flex()
                .id(("page", self.page))
                .size_full()
                .px(px(MARGIN))
                .py_1()
                .gap_3()
                .children(self.controls(cx))
                .when(self.page == 0 && !self.recent.is_empty(), |page| {
                    page.child(self.recent_list(cx))
                })
                .overflow_y_scrollbar(),
        );
        let button = |id: &'static str, label: &'static str| {
            Button::new(id).label(label).min_w(px(BUTTON_WIDTH))
        };
        let files = h_flex()
            .gap_2()
            .child(
                button("open", "Open…")
                    .on_click(cx.listener(|launcher, _, window, cx| launcher.open(window, cx))),
            )
            .child(
                button("save", "Save")
                    .disabled(file.is_some() && !changed)
                    .on_click(cx.listener(|launcher, _, _, cx| launcher.save(false, cx))),
            )
            .child(
                button("save-as", "Save as…")
                    .on_click(cx.listener(|launcher, _, _, cx| launcher.save(true, cx))),
            )
            .child(
                Button::new("updates")
                    .label(if self.updates.ready {
                        "Update ready"
                    } else if self.updates.available.is_some() {
                        "Update available"
                    } else {
                        "Updates"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.updates.visible = true;
                        cx.notify();
                    })),
            )
            .when_some(file, |row, file| {
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pl_2()
                        .truncate()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(match changed {
                            true => format!("Not saved: {file}"),
                            false => file,
                        })
                        .reveal(("file-state", usize::from(changed)), 2., 120),
                )
            });
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(title::bar(true, window, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p(px(MARGIN))
                    .pt_3()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_2()
                            .child(connect.reveal("connect-in", 5., 155))
                            .children(problem),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .gap_3()
                            .child(tabs.reveal("tabs-in", 5., 175))
                            .child(page.reveal(("page-in", self.page), 7., 195)),
                    )
                    .child(files.reveal("files-in", 6., 215)),
            )
    }
}

/// The settings of the last session that this window started.
pub fn default_file() -> PathBuf {
    win::data_directory().join("Default.rdp")
}

fn recent_file() -> PathBuf {
    win::data_directory().join("recent")
}

fn load_recent() -> Vec<String> {
    let text = std::fs::read_to_string(recent_file()).unwrap_or_default();
    text.lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    /// A key on two controls would leave one of them showing an old value.
    #[test]
    fn every_key_has_one_control() {
        let mut keys = HashSet::new();
        for control in PAGES.iter().flat_map(|(_, controls)| *controls) {
            let own: &[&str] = match control {
                Control::Switch { key, .. }
                | Control::Choice { key, .. }
                | Control::Text { key, .. } => &[key],
                Control::Size { keys, .. } => keys,
                Control::Heading(_) => &[],
            };
            for key in own {
                assert!(keys.insert(*key), "{key}");
            }
        }
    }

    #[test]
    fn defaults_are_among_the_choices() {
        for control in PAGES.iter().flat_map(|(_, controls)| *controls) {
            if let Control::Choice { key, options, .. } = control {
                let default = shown(key, Settings::default().int(key));
                assert!(options.iter().any(|(value, _)| *value == default), "{key}");
            }
        }
    }
}
