//! The home screen and connection editor: browse saved computers, double-click to connect,
//! configure settings, and manage app security & themes.
//!
//! Every session runs in a process of its own, so this window writes a connection file and
//! starts the program again with it.

use crate::motion::Reveal as _;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, AssetSource, Bounds, Context, Entity, FocusHandle, Hsla,
    Image, ImageFormat, InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit,
    ParentElement as _, PathPromptOptions, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Subscription, Window, WindowBounds, WindowOptions, div, img,
    linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px, rgb, rgba, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::searchable_list::SearchableListItem;
use gpui_component::select::{Select, SelectEvent, SelectState};
use gpui_component::switch::Switch;
use gpui_component::tab::{Tab, TabBar};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon as UiIcon, IndexPath, Root, Sizable as _, h_flex,
    v_flex,
};
use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use rdp_rust_core::address::Address;
use rdp_rust_core::settings::Settings;
use rdp_rust_core::trust::TrustStore;
use windows::Win32::Foundation::HWND;

use crate::credentials::{self, Kind, SavedLogin};
use crate::drives::{DriveInfo, DriveSelection};
use crate::profiles::{Profile, ProfileStore, format_last_used, group_counts};
use crate::win;

gpui_kit_assets::icon_assets!(
    DialogIcons,
    [
        ArrowLeft,
        CircleX,
        Clock,
        Copy,
        Download,
        FolderInput,
        FolderOpen,
        Info,
        KeyRound,
        LayoutGrid,
        List,
        Monitor,
        Moon,
        Pencil,
        Pin,
        PinOff,
        Play,
        Plus,
        RefreshCw,
        Search,
        Settings,
        Shield,
        Sun,
        SunMoon,
        Trash,
        TriangleAlert,
        Upload,
        X,
        Zap,
    ]
);

/// The least width of a button, so that the buttons in a row are equally wide.
pub const BUTTON_WIDTH: f32 = 108.;
/// Width of the persistent navigation sidebar.
const SIDEBAR_WIDTH: f32 = 204.;
/// Width of each computer card in the responsive wrapping grid.
const CARD_WIDTH: f32 = 208.;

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

/// Layered surface tokens shared across every screen so Home, Editor, Settings, and Updates have
/// consistent depth, contrast, and hover feedback in both dark and light modes.
#[derive(Clone, Copy)]
struct UiPalette {
    canvas: Hsla,
    sidebar: Hsla,
    card: Hsla,
    card_hover: Hsla,
    inset: Hsla,
    nav_hover: Hsla,
    border: Hsla,
    border_strong: Hsla,
    fg: Hsla,
    muted: Hsla,
    accent: Hsla,
    accent_soft: Hsla,
    accent_border: Hsla,
    on_accent: Hsla,
    accent_u32: u32,
    on_accent_u32: u32,
}

impl UiPalette {
    fn current(cx: &App) -> Self {
        let gpui_theme = cx.theme();
        let dark = gpui_theme.mode.is_dark();
        let theme = crate::theme::current(dark);
        let accent: Hsla = rgb(theme.accent).into();
        let on_accent: Hsla = rgb(theme.on_accent).into();
        if dark {
            Self {
                canvas: gpui_theme.background,
                sidebar: gpui_theme.background,
                card: rgb(0x111112).into(),
                card_hover: rgb(0x18181A).into(),
                inset: gpui_theme.background,
                nav_hover: rgba(0xFFFFFF0D).into(),
                border: gpui_theme.border,
                border_strong: rgba(0xFFFFFF1F).into(),
                fg: gpui_theme.foreground,
                muted: gpui_theme.muted_foreground,
                accent,
                accent_soft: accent.opacity(0.14),
                accent_border: accent.opacity(0.45),
                on_accent,
                accent_u32: theme.accent,
                on_accent_u32: theme.on_accent,
            }
        } else {
            Self {
                canvas: gpui_theme.background,
                sidebar: gpui_theme.secondary,
                card: gpui_theme.background,
                card_hover: gpui_theme.secondary,
                inset: gpui_theme.secondary,
                nav_hover: rgba(0x0F172A0D).into(),
                border: gpui_theme.border,
                border_strong: gpui_theme.border,
                fg: gpui_theme.foreground,
                muted: gpui_theme.muted_foreground,
                accent,
                accent_soft: accent.opacity(0.11),
                accent_border: accent.opacity(0.42),
                on_accent,
                accent_u32: theme.accent,
                on_accent_u32: theme.on_accent,
            }
        }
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
            bar.title = Some(win::APP_NAME.into());
        }
        options
    }

    pub fn bar(buttons: bool, window: &Window, cx: &App) -> impl IntoElement + use<> {
        let palette = crate::theme::current(cx.theme().mode.is_dark());
        let svg = format!(
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">"##,
                r##"<defs>"##,
                r##"<linearGradient id="o" x2=".35" y2="1"><stop stop-color="#{:06x}"/><stop offset="1" stop-color="#{:06x}"/></linearGradient>"##,
                r##"<linearGradient id="d" x2=".25" y2="1"><stop stop-color="#{:06x}"/><stop offset="1" stop-color="#{:06x}"/></linearGradient>"##,
                r##"</defs>"##,
                r##"<rect x="1" y="1" width="22" height="22" rx="5" fill="url(#o)"/>"##,
                r##"<rect x="3.5" y="3.5" width="17" height="17" rx="3" fill="url(#d)"/>"##,
                r##"<path d="M7 7 19 12 14 14 12 19z" fill="#fff"/>"##,
                r##"</svg>"##
            ),
            palette.logo_outer.0, palette.logo_outer.1, palette.logo_inner.0, palette.logo_inner.1,
        );
        let logo = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.into_bytes()));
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
                    .child(img(logo).size(px(LOGO)))
                    .child(win::APP_NAME)
                    .when(win::IS_DEV, |row| {
                        row.child(
                            div()
                                .px_1p5()
                                .rounded_sm()
                                .bg(rgb(palette.badge_bg))
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(rgb(palette.badge_fg))
                                .child("DEV"),
                        )
                    }),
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
    /// Visual local-drive picker bound to `drivestoredirect`.
    Drives {
        key: &'static str,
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
            Control::Heading("Multi-monitor"),
            switch("use multimon", "Use all monitors in full screen"),
            Control::Text {
                key: "selectedmonitors",
                label: "Selected monitors",
                hint: "All. Or indices such as 0,1",
            },
            switch("span monitors", "Span monitors as one desktop"),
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
            Control::Heading("Drives"),
            Control::Drives {
                key: "drivestoredirect",
            },
            Control::Heading("Available in the session"),
            switch("redirectclipboard", "Clipboard"),
            switch("redirectprinters", "Printers"),
            switch("redirectsmartcards", "Smart cards"),
            switch("redirectwebauthn", "Security keys and Windows Hello"),
            switch("redirectcomports", "Ports"),
            switch("audiocapturemode", "Microphone"),
            switch("redirectcameras", "Cameras"),
            switch("enable text input", "IME text input"),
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
            Control::Heading("Transport and graphics"),
            switch("use udp transport", "Use UDP transport when available"),
            switch("use graphics pipeline", "Graphics pipeline (EGFX)"),
            switch("use h264", "Hardware H.264 decoding"),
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
            switch(
                "remote guard",
                "Remote Credential Guard (delegate no password)",
            ),
            Control::Heading("Hyper-V VMConnect"),
            Control::Text {
                key: "vmconnect",
                label: "VM ID",
                hint: "Optional Hyper-V VM GUID (port 2179)",
            },
            switch("vmconnect basic", "Basic VM console mode"),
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

#[derive(Clone)]
struct ThemePresetItem {
    id: &'static str,
    label: &'static str,
}

impl SearchableListItem for ThemePresetItem {
    type Value = &'static str;

    fn title(&self) -> SharedString {
        self.label.into()
    }

    fn value(&self) -> &&'static str {
        &self.id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Home,
    Editor,
    Settings,
    Updates,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Filter {
    All,
    Pinned,
    Recent,
    Group(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewMode {
    Grid,
    List,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reachability {
    Checking,
    Online,
    Offline,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
struct UiPrefs {
    #[serde(default = "default_true")]
    show_reachability: bool,
}

fn default_true() -> bool {
    true
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            show_reachability: true,
        }
    }
}

impl UiPrefs {
    fn path() -> PathBuf {
        win::data_directory().join("ui.json")
    }

    fn load() -> Self {
        std::fs::read(Self::path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(self) {
        if let Ok(bytes) = serde_json::to_vec_pretty(&self) {
            let _ = std::fs::write(Self::path(), bytes);
        }
    }
}

/// What a control shows for a value. 4 is how mstsc writes "no gateway" into a file without one.
fn shown(key: &str, value: i64) -> i64 {
    match (key, value) {
        ("gatewayusagemethod", 4) => 0,
        _ => value,
    }
}

/// Deterministic dot + subtle pure-black header gradient colors for a group name.
fn group_colors(group: &str) -> (u32, u32, u32) {
    const PALETTE: &[(u32, u32, u32)] = &[
        (0x38BDF8, 0x101C26, 0x09090B), // Sky Blue
        (0x34D399, 0x0E1F1A, 0x09090B), // Emerald
        (0xA78BFA, 0x1A1326, 0x09090B), // Violet
        (0xFBBF24, 0x21190E, 0x09090B), // Amber
        (0xFB7185, 0x241118, 0x09090B), // Rose
        (0x22D3EE, 0x0E1D22, 0x09090B), // Cyan
    ];
    let trimmed = group.trim();
    if trimmed.is_empty() {
        return (0x38BDF8, 0x141416, 0x09090B);
    }
    let hash = trimmed.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    PALETTE[hash % PALETTE.len()]
}

struct Launcher {
    screen: Screen,
    filter: Filter,
    view_mode: ViewMode,
    /// Incremented on screen/filter/view switches to replay subtle entrance animations.
    nav_seq: u64,
    home_focus: FocusHandle,
    updates: crate::updates::Updates,
    settings: Settings,
    /// The settings as they are in `file`.
    saved: Vec<u8>,
    /// Where "Save" writes when editing an external `.rdp` file.
    file: Option<PathBuf>,
    recent: Vec<String>,
    profile_store: ProfileStore,
    profiles: Vec<Profile>,
    thumbnails: HashMap<String, Arc<Image>>,
    reachability: HashMap<String, Reachability>,
    reachability_seq: u64,
    ui_prefs: UiPrefs,
    selected_profile_id: Option<String>,
    editing_profile_id: Option<String>,
    profile_query: String,
    profile_search: Entity<InputState>,
    profile_name: Entity<InputState>,
    profile_group: Entity<InputState>,
    profile_notes: Entity<InputState>,
    profile_mac: Entity<InputState>,
    quick_connect_open: bool,
    quick_connect_input: Entity<InputState>,
    local_drives: Vec<DriveInfo>,
    saved_logins: Vec<SavedLogin>,
    trusted_hosts: Vec<(String, String)>,
    approved_count: usize,
    theme_select: Entity<SelectState<Vec<ThemePresetItem>>>,
    theme_hex_input: Entity<InputState>,
    library_status: Option<SharedString>,
    page: usize,
    problem: Option<SharedString>,
    computer: Entity<InputState>,
    texts: HashMap<&'static str, Entity<InputState>>,
    choices: HashMap<&'static str, Entity<SelectState<Vec<Choice>>>>,
    subscriptions: Vec<Subscription>,
    _aux_subscriptions: Vec<Subscription>,
}

/// Shows the window and returns when it is closed.
pub fn run(
    settings: Settings,
    file: Option<PathBuf>,
    leader: Option<std::fs::File>,
    open_updates: bool,
) {
    gpui_platform::application()
        .with_assets(Icons)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            let bounds = Bounds::centered(None, size(px(900.), px(620.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(700.), px(480.))),
                ..title::window_options()
            };
            let opened = cx.open_window(options, move |window, cx| {
                crate::theme::apply(Some(window), cx);
                if let Ok(RawWindowHandle::Win32(handle)) =
                    window.window_handle().map(|handle| handle.as_raw())
                {
                    win::set_taskbar_icon(HWND(handle.hwnd.get() as _));
                }
                let launcher =
                    cx.new(|cx| Launcher::new(settings, file, leader, open_updates, window, cx));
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
        open_updates: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if leader.is_some() {
            cx.spawn(async move |launcher, cx| {
                let mut ms = 1000;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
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

        let updates = crate::updates::Updates::new(leader, open_updates);
        let initial_screen = if updates.visible {
            Screen::Updates
        } else if file.is_some() {
            Screen::Editor
        } else {
            Screen::Home
        };

        let profile_store = ProfileStore::open_default();
        let profiles = profile_store.list();
        let selected_profile_id = profiles.first().map(|p| p.id.clone());

        let profile_search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search computers, hosts, notes…"));
        let profile_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Studio Workstation"));
        let profile_group =
            cx.new(|cx| InputState::new(window, cx).placeholder("Work, Home Lab, Servers…"));
        let profile_notes =
            cx.new(|cx| InputState::new(window, cx).placeholder("Optional note, e.g. Needs VPN"));
        let profile_mac = cx.new(|cx| InputState::new(window, cx).placeholder("AA:BB:CC:DD:EE:FF"));
        let quick_connect_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("computer:3389 or hostname")
                .default_value(settings.text("full address").to_owned())
        });

        let mut aux_subscriptions = Vec::new();
        aux_subscriptions.push(cx.subscribe_in(
            &profile_search,
            window,
            |launcher, input, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    launcher.profile_query = input.read(cx).value().to_string();
                    launcher.ensure_selection_visible();
                    cx.notify();
                }
            },
        ));
        aux_subscriptions.push(cx.subscribe_in(
            &quick_connect_input,
            window,
            |launcher, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    launcher.launch_quick_connect(window, cx);
                }
            },
        ));
        for field in [&profile_name, &profile_group, &profile_notes, &profile_mac] {
            aux_subscriptions.push(cx.subscribe_in(field, window, |launcher, _, event, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    launcher.save_editor_profile(cx);
                }
            }));
        }
        aux_subscriptions.push(
            cx.observe_window_activation(window, |launcher, window, cx| {
                if window.is_window_active() && launcher.screen == Screen::Home {
                    launcher.reload_profiles();
                    launcher.probe_reachability(cx);
                    cx.notify();
                }
            }),
        );

        let theme_cfg = crate::theme::load_config();
        let theme_hex_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("#38BDF8")
                .default_value(theme_cfg.accent.clone().unwrap_or_default())
        });
        aux_subscriptions.push(cx.subscribe_in(
            &theme_hex_input,
            window,
            |launcher, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    launcher.apply_custom_accent_hex(window, cx);
                }
            },
        ));
        let theme_items: Vec<ThemePresetItem> = crate::theme::PRESETS
            .iter()
            .map(|&(id, label)| ThemePresetItem { id, label })
            .collect();
        let theme_selected = theme_items
            .iter()
            .position(|item| item.id == theme_cfg.preset)
            .or(Some(0))
            .map(IndexPath::new);
        let theme_select = cx.new(|cx| SelectState::new(theme_items, theme_selected, window, cx));
        aux_subscriptions.push(cx.subscribe_in(
            &theme_select,
            window,
            |launcher, _, event: &SelectEvent<Vec<ThemePresetItem>>, window, cx| {
                let SelectEvent::Confirm(Some(preset)) = event else {
                    return;
                };
                let mut cfg = crate::theme::load_config();
                cfg.preset = (*preset).to_owned();
                cfg.accent = None;
                cfg.accent_hover = None;
                cfg.accent_active = None;
                cfg.on_accent = None;
                let _ = crate::theme::save_config(&cfg);
                launcher
                    .theme_hex_input
                    .update(cx, |input, cx| input.set_value("", window, cx));
                crate::theme::apply(Some(window), cx);
                cx.notify();
            },
        ));

        let home_focus = cx.focus_handle();
        let mut launcher = Self {
            screen: initial_screen,
            filter: Filter::All,
            view_mode: ViewMode::Grid,
            nav_seq: 1,
            home_focus,
            updates,
            saved: settings.file.to_bytes(),
            settings,
            file,
            recent: load_recent(),
            profile_store,
            profiles,
            thumbnails: HashMap::new(),
            reachability: HashMap::new(),
            reachability_seq: 0,
            ui_prefs: UiPrefs::load(),
            selected_profile_id,
            editing_profile_id: None,
            profile_query: String::new(),
            profile_search,
            profile_name,
            profile_group,
            profile_notes,
            profile_mac,
            quick_connect_open: false,
            quick_connect_input,
            local_drives: crate::drives::list_drives(),
            saved_logins: Vec::new(),
            trusted_hosts: Vec::new(),
            approved_count: 0,
            theme_select,
            theme_hex_input,
            library_status: None,
            page: 0,
            problem: None,
            computer: cx.new(|cx| InputState::new(window, cx)),
            texts: HashMap::new(),
            choices: HashMap::new(),
            subscriptions: Vec::new(),
            _aux_subscriptions: aux_subscriptions,
        };
        launcher.reload_thumbnails();
        launcher.refresh_security_data();
        launcher.fill(window, cx);
        if launcher.screen == Screen::Home {
            launcher.probe_reachability(cx);
        }
        if launcher.screen == Screen::Editor {
            launcher
                .computer
                .update(cx, |input, cx| input.focus(window, cx));
        } else {
            window.focus(&launcher.home_focus, cx);
        }
        launcher
    }

    fn bump_nav(&mut self) {
        self.nav_seq = self.nav_seq.wrapping_add(1);
    }

    fn reload_profiles(&mut self) {
        self.profiles = self.profile_store.list();
        self.reload_thumbnails();
        if let Filter::Group(group) = &self.filter
            && !self.profiles.iter().any(|p| p.group == *group)
        {
            self.filter = Filter::All;
        }
        self.ensure_selection_visible();
    }

    fn reload_thumbnails(&mut self) {
        self.thumbnails.clear();
        for profile in &self.profiles {
            if let Some(bytes) = self.profile_store.load_thumbnail(&profile.id) {
                self.thumbnails.insert(
                    profile.id.clone(),
                    Arc::new(Image::from_bytes(ImageFormat::Bmp, bytes)),
                );
            }
        }
    }

    fn visible_profiles(&self) -> Vec<Profile> {
        self.profiles
            .iter()
            .filter(|profile| {
                let matches_filter = match &self.filter {
                    Filter::All => true,
                    Filter::Pinned => profile.pinned,
                    Filter::Recent => profile.last_used > 0,
                    Filter::Group(g) => profile.group.eq_ignore_ascii_case(g),
                };
                matches_filter && profile.matches(&self.profile_query)
            })
            .cloned()
            .collect()
    }

    fn probe_reachability(&mut self, cx: &mut Context<Self>) {
        if !self.ui_prefs.show_reachability || self.profiles.is_empty() {
            self.reachability.clear();
            return;
        }
        self.reachability_seq = self.reachability_seq.wrapping_add(1);
        let seq = self.reachability_seq;
        let targets: Vec<(String, String, u16)> = self
            .profiles
            .iter()
            .filter_map(|p| {
                let raw = if !p.gateway.trim().is_empty() && p.badges.iter().any(|b| b == "Gateway")
                {
                    p.gateway.as_str()
                } else {
                    p.address.as_str()
                };
                let parsed = Address::parse(raw)?;
                let default_port =
                    if !p.gateway.trim().is_empty() && p.badges.iter().any(|b| b == "Gateway") {
                        443
                    } else {
                        3389
                    };
                Some((
                    p.id.clone(),
                    parsed.host,
                    parsed.port.unwrap_or(default_port),
                ))
            })
            .collect();
        for (id, _, _) in &targets {
            self.reachability
                .entry(id.clone())
                .or_insert(Reachability::Checking);
        }
        for (id, host, port) in targets {
            cx.spawn(async move |launcher, cx| {
                let online = cx
                    .background_executor()
                    .spawn(async move {
                        crate::wol::is_port_reachable(&host, port, Duration::from_millis(650))
                    })
                    .await;
                let _ = launcher.update(cx, |this, cx| {
                    if this.reachability_seq == seq && this.ui_prefs.show_reachability {
                        this.reachability.insert(
                            id,
                            if online {
                                Reachability::Online
                            } else {
                                Reachability::Offline
                            },
                        );
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn toggle_pin_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.profile_store.toggle_pin(id) {
            Ok(_) => {
                self.problem = None;
                self.reload_profiles();
                cx.notify();
            }
            Err(error) => {
                self.problem = Some(crate::dialog::explain(&error).into());
                cx.notify();
            }
        }
    }

    fn set_theme_mode(&mut self, mode: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut cfg = crate::theme::load_config();
        cfg.mode = mode.to_owned();
        let _ = crate::theme::save_config(&cfg);
        crate::theme::apply(Some(window), cx);
        cx.notify();
    }

    fn select_accent_swatch(&mut self, hex: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut cfg = crate::theme::load_config();
        cfg.accent = Some(hex.to_owned());
        cfg.accent_hover = None;
        cfg.accent_active = None;
        cfg.on_accent = None;
        let _ = crate::theme::save_config(&cfg);
        self.theme_hex_input
            .update(cx, |input, cx| input.set_value(hex.to_owned(), window, cx));
        self.problem = None;
        crate::theme::apply(Some(window), cx);
        cx.notify();
    }

    fn apply_custom_accent_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.theme_hex_input.read(cx).value().to_string();
        if raw.trim().is_empty() {
            self.reset_custom_accent(window, cx);
            return;
        }
        let Some(hex) = crate::theme::normalize_hex(&raw) else {
            self.problem = Some("Enter a 6-digit hex color such as #38BDF8.".into());
            cx.notify();
            return;
        };
        self.select_accent_swatch(&hex, window, cx);
    }

    fn reset_custom_accent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut cfg = crate::theme::load_config();
        cfg.accent = None;
        cfg.accent_hover = None;
        cfg.accent_active = None;
        cfg.on_accent = None;
        let _ = crate::theme::save_config(&cfg);
        self.theme_hex_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.problem = None;
        crate::theme::apply(Some(window), cx);
        cx.notify();
    }

    fn import_rdp_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select a folder of .rdp files".into()),
        });
        cx.spawn_in(window, async move |launcher, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            let _ = launcher.update(cx, |launcher, cx| {
                match launcher.profile_store.import_rdp_folder(&folder, "") {
                    Ok(count) => {
                        let group = folder
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Imported");
                        launcher.reload_profiles();
                        launcher.probe_reachability(cx);
                        launcher.problem = None;
                        launcher.library_status = Some(if count == 0 {
                            "No valid .rdp files were found in that folder.".into()
                        } else {
                            format!(
                                "Imported {count} {} into group \"{group}\".",
                                if count == 1 { "computer" } else { "computers" }
                            )
                            .into()
                        });
                    }
                    Err(error) => {
                        launcher.problem = Some(crate::dialog::explain(&error).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn export_library_backup(&mut self, cx: &mut Context<Self>) {
        let folder = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
        let chosen = cx.prompt_for_new_path(&folder, Some("rdp-rust-library.json"));
        cx.spawn(async move |launcher, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let _ = launcher.update(cx, |launcher, cx| {
                match launcher.profile_store.export_backup(&path) {
                    Ok(count) => {
                        launcher.problem = None;
                        launcher.library_status = Some(
                            format!(
                                "Exported {count} {} to {} (passwords excluded).",
                                if count == 1 { "computer" } else { "computers" },
                                path.file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_else(|| path.display().to_string()),
                            )
                            .into(),
                        );
                    }
                    Err(error) => {
                        launcher.problem = Some(crate::dialog::explain(&error).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn import_library_backup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select an RDP Rust library backup (.json)".into()),
        });
        cx.spawn_in(window, async move |launcher, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = launcher.update(cx, |launcher, cx| {
                match launcher.profile_store.import_backup(&path) {
                    Ok(count) => {
                        launcher.reload_profiles();
                        launcher.probe_reachability(cx);
                        launcher.problem = None;
                        launcher.library_status = Some(
                            format!(
                                "Imported {count} {} from backup.",
                                if count == 1 { "computer" } else { "computers" }
                            )
                            .into(),
                        );
                    }
                    Err(error) => {
                        launcher.problem = Some(crate::dialog::explain(&error).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_selection_visible(&mut self) {
        let visible = self.visible_profiles();
        let still_visible = self
            .selected_profile_id
            .as_deref()
            .is_some_and(|id| visible.iter().any(|p| p.id == id));
        if !still_visible {
            self.selected_profile_id = visible.first().map(|p| p.id.clone());
        }
    }

    fn refresh_security_data(&mut self) {
        self.saved_logins = credentials::list_saved();
        self.trusted_hosts = TrustStore::load(win::data_directory().join("known_hosts"))
            .map(|store| store.list())
            .unwrap_or_default();
        self.approved_count = TrustStore::load(win::data_directory().join("approved_files"))
            .map(|store| store.list().len())
            .unwrap_or(0);
    }

    fn navigate_home(&mut self, filter: Filter, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.screen != Screen::Home || self.filter != filter;
        self.screen = Screen::Home;
        self.filter = filter;
        self.problem = None;
        self.reload_profiles();
        if changed {
            self.bump_nav();
            self.probe_reachability(cx);
        }
        window.focus(&self.home_focus, cx);
        cx.notify();
    }

    fn navigate_screen(&mut self, screen: Screen, cx: &mut Context<Self>) {
        if self.screen != screen {
            self.screen = screen;
            self.problem = None;
            self.bump_nav();
        }
        if screen == Screen::Settings {
            self.refresh_security_data();
        }
        cx.notify();
    }

    fn open_new_computer(
        &mut self,
        prefill_address: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut settings = Settings::default();
        if let Some(addr) = prefill_address {
            settings.set_text("full address", addr.trim());
        }
        let default_group = match &self.filter {
            Filter::Group(g) => g.clone(),
            _ => String::new(),
        };
        self.saved = settings.file.to_bytes();
        self.settings = settings;
        self.file = None;
        self.editing_profile_id = None;
        self.page = 0;
        self.problem = None;
        self.profile_name
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.profile_group
            .update(cx, |input, cx| input.set_value(default_group, window, cx));
        self.profile_notes
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.profile_mac
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.screen = Screen::Editor;
        self.bump_nav();
        self.fill(window, cx);
        self.computer
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn open_edit_profile(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        match self.profile_store.load_settings(id) {
            Ok(settings) => {
                self.saved = settings.file.to_bytes();
                self.settings = settings;
                self.file = None;
                self.editing_profile_id = Some(profile.id.clone());
                self.selected_profile_id = Some(profile.id.clone());
                self.page = 0;
                self.problem = None;
                self.profile_name
                    .update(cx, |input, cx| input.set_value(profile.name, window, cx));
                self.profile_group
                    .update(cx, |input, cx| input.set_value(profile.group, window, cx));
                self.profile_notes
                    .update(cx, |input, cx| input.set_value(profile.notes, window, cx));
                self.profile_mac.update(cx, |input, cx| {
                    input.set_value(profile.mac_address, window, cx)
                });
                self.screen = Screen::Editor;
                self.bump_nav();
                self.fill(window, cx);
                cx.notify();
            }
            Err(error) => {
                self.problem = Some(crate::dialog::explain(&error).into());
                cx.notify();
            }
        }
    }

    fn save_editor_profile(&mut self, cx: &mut Context<Self>) -> Option<Profile> {
        let name = self.profile_name.read(cx).value().to_string();
        let group = self.profile_group.read(cx).value().to_string();
        let notes = self.profile_notes.read(cx).value().to_string();
        let mac_raw = self.profile_mac.read(cx).value().trim().to_owned();
        let mac = if mac_raw.is_empty() {
            String::new()
        } else if let Some(parsed) = crate::wol::parse_mac(&mac_raw) {
            crate::wol::format_mac(parsed)
        } else {
            self.problem =
                Some("Enter a valid Wake-on-LAN MAC address such as AA:BB:CC:DD:EE:FF.".into());
            cx.notify();
            return None;
        };
        match self.profile_store.save_with_meta(
            self.editing_profile_id.as_deref(),
            &name,
            &group,
            &notes,
            &mac,
            None,
            &self.settings,
        ) {
            Ok(saved) => {
                self.editing_profile_id = Some(saved.id.clone());
                self.selected_profile_id = Some(saved.id.clone());
                self.saved = self.settings.file.to_bytes();
                self.problem = None;
                self.reload_profiles();
                cx.notify();
                Some(saved)
            }
            Err(error) => {
                self.problem = Some(crate::dialog::explain(&error).into());
                cx.notify();
                None
            }
        }
    }

    fn connect_profile(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.profile_store.load_settings(id) {
            Ok(settings) => {
                self.selected_profile_id = Some(id.to_owned());
                self.problem = None;
                match self.spawn_session(&settings, Some(id)) {
                    Ok(()) => window.remove_window(),
                    Err(error) => {
                        self.problem = Some(crate::dialog::explain(&error).into());
                        cx.notify();
                    }
                }
            }
            Err(error) => {
                self.problem = Some(crate::dialog::explain(&error).into());
                cx.notify();
            }
        }
    }

    fn duplicate_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        match self.profile_store.duplicate(id) {
            Ok(copy) => {
                self.selected_profile_id = Some(copy.id.clone());
                self.problem = None;
                self.reload_profiles();
                cx.notify();
            }
            Err(error) => {
                self.problem = Some(crate::dialog::explain(&error).into());
                cx.notify();
            }
        }
    }

    fn delete_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Err(error) = self.profile_store.delete(id) {
            self.problem = Some(crate::dialog::explain(&error).into());
            cx.notify();
        } else {
            if self.editing_profile_id.as_deref() == Some(id) {
                self.editing_profile_id = None;
                self.screen = Screen::Home;
                self.bump_nav();
            }
            self.reload_profiles();
            cx.notify();
        }
    }

    fn launch_quick_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.quick_connect_input.read(cx).value().trim().to_owned();
        if address.is_empty() {
            self.problem = Some("Enter a computer name or address.".into());
            cx.notify();
            return;
        }
        let mut settings = Settings::default();
        settings.set_text("full address", &address);
        match self.spawn_session(&settings, None) {
            Ok(()) => window.remove_window(),
            Err(error) => {
                self.problem = Some(crate::dialog::explain(&error).into());
                cx.notify();
            }
        }
    }

    fn on_home_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control;
        if ctrl && key.eq_ignore_ascii_case("n") {
            self.open_new_computer(None, window, cx);
            cx.stop_propagation();
            return;
        }
        if self.screen != Screen::Home {
            if key == "escape"
                && self.screen == Screen::Editor
                && self.home_focus.is_focused(window)
            {
                let filter = self.filter.clone();
                self.navigate_home(filter, window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if ctrl && key.eq_ignore_ascii_case("f") {
            self.profile_search
                .update(cx, |input, cx| input.focus(window, cx));
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            if self.quick_connect_open {
                self.quick_connect_open = false;
                window.focus(&self.home_focus, cx);
                cx.notify();
                cx.stop_propagation();
                return;
            }
            if !self.profile_query.is_empty() {
                self.profile_query.clear();
                self.profile_search
                    .update(cx, |input, cx| input.set_value("", window, cx));
                self.ensure_selection_visible();
                window.focus(&self.home_focus, cx);
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        if !self.home_focus.is_focused(window) {
            return;
        }
        let visible = self.visible_profiles();
        if visible.is_empty() {
            return;
        }
        let current = self
            .selected_profile_id
            .as_deref()
            .and_then(|id| visible.iter().position(|p| p.id == id))
            .unwrap_or(0);
        let step = match self.view_mode {
            ViewMode::Grid => 3isize,
            ViewMode::List => 1isize,
        };
        let next = match key {
            "right" => Some((current + 1).min(visible.len() - 1)),
            "left" => Some(current.saturating_sub(1)),
            "down" => Some(((current as isize) + step).min((visible.len() - 1) as isize) as usize),
            "up" => Some(((current as isize) - step).max(0) as usize),
            "enter" => {
                let id = visible[current].id.clone();
                self.connect_profile(&id, window, cx);
                cx.stop_propagation();
                return;
            }
            _ => None,
        };
        if let Some(index) = next {
            self.selected_profile_id = Some(visible[index].id.clone());
            cx.notify();
            cx.stop_propagation();
        }
    }

    /// Makes the controls show the current settings.
    fn fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.subscriptions.clear();
        let address = self.settings.text("full address").to_owned();
        self.computer = self.text_input(
            "full address",
            address,
            "host.example.com or 192.168.1.10:3389",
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
                Control::Switch { .. } | Control::Drives { .. } | Control::Heading(_) => {}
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
                InputEvent::PressEnter { .. } => launcher.connect_from_editor(window, cx),
                _ => {}
            },
        ));
        input
    }

    fn connect_from_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let profile_id = if self.file.is_none() {
            let Some(saved) = self.save_editor_profile(cx) else {
                return;
            };
            Some(saved.id)
        } else {
            None
        };
        let settings = self.settings.clone();
        match self.spawn_session(&settings, profile_id.as_deref()) {
            Ok(()) => window.remove_window(),
            Err(error) => {
                self.problem = Some(crate::dialog::explain(&error).into());
                cx.notify();
            }
        }
    }

    fn spawn_session(
        &mut self,
        settings: &Settings,
        profile_id: Option<&str>,
    ) -> anyhow::Result<()> {
        use anyhow::Context as _;

        let address = settings.text("full address").to_owned();
        anyhow::ensure!(
            !address.is_empty(),
            "Enter the name or address of a computer."
        );
        anyhow::ensure!(
            settings.target().is_some(),
            "\"{address}\" is not a computer name or address."
        );
        for (key, name) in [("desktopwidth", "width"), ("desktopheight", "height")] {
            let value = settings.int(key);
            if value != 0 && !(200..=8192).contains(&value) {
                self.show_page_of(key);
            }
            anyhow::ensure!(
                value == 0 || (200..=8192).contains(&value),
                "The {name} must be from 200 to 8192."
            );
        }
        let gateway = settings.text("gatewayhostname").to_owned();
        let uses_gateway = matches!(settings.int("gatewayusagemethod"), 1 | 2);
        if uses_gateway && Address::parse(&gateway).is_none() {
            self.show_page_of("gatewayhostname");
            anyhow::ensure!(!gateway.is_empty(), "Enter the name of the gateway.");
            anyhow::bail!("\"{gateway}\" is not a gateway name.");
        }
        let path = default_file();
        std::fs::write(&path, settings.file.to_bytes())
            .with_context(|| format!("{} cannot be written", path.display()))?;
        let mut command = std::process::Command::new(std::env::current_exe()?);
        command.arg(&path);
        if let Some(id) = profile_id {
            command.env(crate::session::PROFILE_ID_ENV, id);
            if let Some(mac) = self
                .profiles
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.mac_address.trim())
                .filter(|mac| !mac.is_empty())
            {
                command.env(crate::session::WOL_MAC_ENV, mac);
            } else {
                command.env_remove(crate::session::WOL_MAC_ENV);
            }
        } else {
            command.env_remove(crate::session::PROFILE_ID_ENV);
            command.env_remove(crate::session::WOL_MAC_ENV);
        }
        command.spawn().context("The session did not start")?;
        if let Some(id) = profile_id {
            self.profile_store.touch(id);
        }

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
            | Control::Text { key: own, .. }
            | Control::Drives { key: own } => *own == key,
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

    fn open_rdp_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                        let stem = path
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        launcher.saved = settings.file.to_bytes();
                        launcher.settings = settings;
                        launcher.file = Some(path);
                        launcher.editing_profile_id = None;
                        launcher.page = 0;
                        launcher.problem = None;
                        launcher.profile_name.update(cx, |input, cx| {
                            input.set_value(stem, window, cx);
                        });
                        launcher
                            .profile_group
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        launcher
                            .profile_notes
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        launcher
                            .profile_mac
                            .update(cx, |input, cx| input.set_value("", window, cx));
                        launcher.screen = Screen::Editor;
                        launcher.bump_nav();
                        launcher.fill(window, cx);
                    }
                    Err(error) => launcher.problem = Some(crate::dialog::explain(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_rdp_file(&mut self, ask: bool, cx: &mut Context<Self>) {
        if let Some(path) = self.file.clone().filter(|_| !ask) {
            return self.write_rdp_file(path, cx);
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
            let _ = launcher.update(cx, |launcher, cx| launcher.write_rdp_file(path, cx));
        })
        .detach();
    }

    fn write_rdp_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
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

    // ---- Persistent Left Sidebar (Shared across ALL screens) ----

    fn render_sidebar(&self, ui: UiPalette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let all_count = self.profiles.len();
        let pinned_count = self.profiles.iter().filter(|p| p.pinned).count();
        let recent_count = self.profiles.iter().filter(|p| p.last_used > 0).count();
        let groups = group_counts(&self.profiles);

        let nav_row = |id: SharedString,
                       icon: Option<&'static str>,
                       dot: Option<u32>,
                       label: String,
                       count: Option<usize>,
                       active: bool,
                       on_click: Box<
            dyn Fn(&mut Launcher, &mut Window, &mut Context<Launcher>),
        >| {
            h_flex()
                .id(id)
                .w_full()
                .h(px(32.))
                .px_2p5()
                .gap_2()
                .items_center()
                .justify_between()
                .rounded_md()
                .border_1()
                .border_color(if active {
                    ui.accent_border
                } else {
                    gpui::transparent_black()
                })
                .when(active, |row| row.bg(ui.accent_soft))
                .cursor_pointer()
                .text_sm()
                .when(active, |row| row.font_weight(gpui::FontWeight::MEDIUM))
                .text_color(if active { ui.fg } else { ui.muted })
                .hover(move |style| {
                    if active {
                        style.bg(ui.accent_soft).text_color(ui.fg)
                    } else {
                        style.bg(ui.nav_hover).text_color(ui.fg)
                    }
                })
                .on_click(cx.listener(move |launcher, _, window, cx| {
                    on_click(launcher, window, cx);
                }))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .when_some(icon, |row, path| {
                            row.child(
                                UiIcon::default()
                                    .path(path)
                                    .size(px(14.))
                                    .flex_none()
                                    .text_color(if active { ui.accent } else { ui.muted }),
                            )
                        })
                        .when_some(dot, |row, color| {
                            row.child(div().size(px(8.)).flex_none().rounded_full().bg(rgb(color)))
                        })
                        .child(div().flex_1().min_w_0().truncate().child(label)),
                )
                .when_some(count, |row, count| {
                    row.child(
                        div()
                            .px_1p5()
                            .py(px(1.))
                            .rounded_full()
                            .text_size(px(10.5))
                            .font_weight(if active {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::MEDIUM
                            })
                            .bg(if active { ui.accent } else { ui.inset })
                            .text_color(if active { ui.on_accent } else { ui.muted })
                            .child(count.to_string()),
                    )
                })
        };

        let on_home = self.screen == Screen::Home;
        let mut library = v_flex()
            .gap(px(3.))
            .child(sidebar_label("LIBRARY", ui))
            .child(nav_row(
                "nav-all".into(),
                Some("icons/monitor.svg"),
                None,
                "All Computers".into(),
                Some(all_count),
                on_home && self.filter == Filter::All,
                Box::new(|launcher, window, cx| {
                    launcher.navigate_home(Filter::All, window, cx);
                }),
            ))
            .child(nav_row(
                "nav-pinned".into(),
                Some("icons/pin.svg"),
                None,
                "Pinned".into(),
                Some(pinned_count),
                on_home && self.filter == Filter::Pinned,
                Box::new(|launcher, window, cx| {
                    launcher.navigate_home(Filter::Pinned, window, cx);
                }),
            ))
            .child(nav_row(
                "nav-recent".into(),
                Some("icons/clock.svg"),
                None,
                "Recent".into(),
                Some(recent_count),
                on_home && self.filter == Filter::Recent,
                Box::new(|launcher, window, cx| {
                    launcher.navigate_home(Filter::Recent, window, cx);
                }),
            ));

        if !groups.is_empty() {
            library = library.child(div().pt_3().child(sidebar_label("GROUPS", ui)));
            for (index, (group, count)) in groups.into_iter().enumerate() {
                let (dot, _, _) = group_colors(&group);
                let active = on_home && matches!(&self.filter, Filter::Group(g) if g == &group);
                let group_click = group.clone();
                library = library.child(nav_row(
                    format!("nav-group-{index}").into(),
                    None,
                    Some(dot),
                    group,
                    Some(count),
                    active,
                    Box::new(move |launcher, window, cx| {
                        launcher.navigate_home(Filter::Group(group_click.clone()), window, cx);
                    }),
                ));
            }
        }

        let updates_label = if self.updates.ready {
            "Update ready"
        } else if self.updates.available.is_some() {
            "Update available"
        } else {
            "Updates"
        };

        let footer = v_flex()
            .pt_2p5()
            .gap(px(3.))
            .border_t_1()
            .border_color(ui.border)
            .child(nav_row(
                "nav-open-rdp".into(),
                Some("icons/folder-open.svg"),
                None,
                "Open .rdp…".into(),
                None,
                false,
                Box::new(|launcher, window, cx| launcher.open_rdp_file(window, cx)),
            ))
            .child(nav_row(
                "nav-settings".into(),
                Some("icons/settings.svg"),
                None,
                "Settings & Theme".into(),
                None,
                self.screen == Screen::Settings,
                Box::new(|launcher, _, cx| {
                    launcher.navigate_screen(Screen::Settings, cx);
                }),
            ))
            .child(nav_row(
                "nav-updates".into(),
                Some("icons/refresh-cw.svg"),
                (self.updates.ready || self.updates.available.is_some()).then_some(ui.accent_u32),
                updates_label.into(),
                None,
                self.screen == Screen::Updates,
                Box::new(|launcher, _, cx| {
                    launcher.navigate_screen(Screen::Updates, cx);
                }),
            ));

        v_flex()
            .w(px(SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .p_3()
            .bg(ui.sidebar)
            .border_r_1()
            .border_color(ui.border)
            .justify_between()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(library.overflow_y_scrollbar()),
            )
            .child(footer)
    }

    // ---- Home Screen ----

    fn render_home_pane(&self, ui: UiPalette, cx: &mut Context<Self>) -> AnyElement {
        let visible = self.visible_profiles();
        let (title_text, subtitle_text) = match &self.filter {
            Filter::All => (
                "Saved Computers".to_owned(),
                "Double-click any computer to start a remote session".to_owned(),
            ),
            Filter::Pinned => (
                "Pinned Computers".to_owned(),
                "Your favorite machines kept at the top of Home and the system tray".to_owned(),
            ),
            Filter::Recent => (
                "Recent Computers".to_owned(),
                "Your most recently connected saved computers".to_owned(),
            ),
            Filter::Group(g) => (
                g.clone(),
                format!(
                    "{} saved {} in this group",
                    visible.len(),
                    if visible.len() == 1 {
                        "computer"
                    } else {
                        "computers"
                    }
                ),
            ),
        };

        let header = workspace_header(
            None,
            title_text,
            subtitle_text,
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    Button::new("quick-connect-toggle")
                        .icon(UiIcon::default().path("icons/zap.svg"))
                        .label("Quick")
                        .on_click(cx.listener(|launcher, _, window, cx| {
                            launcher.quick_connect_open = !launcher.quick_connect_open;
                            if launcher.quick_connect_open {
                                launcher
                                    .quick_connect_input
                                    .update(cx, |input, cx| input.focus(window, cx));
                            }
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("add-pc")
                        .primary()
                        .icon(UiIcon::default().path("icons/plus.svg"))
                        .label("Add PC")
                        .on_click(cx.listener(|launcher, _, window, cx| {
                            launcher.open_new_computer(None, window, cx);
                        })),
                )
                .into_any_element(),
            ui,
        );

        let search_row = h_flex()
            .gap_2()
            .items_center()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.profile_search)
                        .prefix(
                            UiIcon::default()
                                .path("icons/search.svg")
                                .size(px(14.))
                                .text_color(ui.muted),
                        )
                        .cleanable(true),
                ),
            )
            .when(
                self.ui_prefs.show_reachability && !self.profiles.is_empty(),
                |row| {
                    row.child(
                        Button::new("refresh-reachability")
                            .small()
                            .icon(UiIcon::default().path("icons/refresh-cw.svg"))
                            .on_click(cx.listener(|launcher, _, _, cx| {
                                launcher.reachability.clear();
                                launcher.probe_reachability(cx);
                                cx.notify();
                            })),
                    )
                },
            )
            .child(self.render_view_toggle(ui, cx));

        let quick_bar =
            self.quick_connect_open.then(|| {
                h_flex()
                    .p_3()
                    .gap_2p5()
                    .items_center()
                    .rounded_lg()
                    .bg(ui.card)
                    .border_1()
                    .border_color(ui.accent_border)
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(ui.accent)
                            .child(UiIcon::default().path("icons/zap.svg").size(px(13.)))
                            .child("Quick Connect"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.quick_connect_input).small()),
                    )
                    .child(
                        Button::new("qc-connect")
                            .small()
                            .primary()
                            .label("Connect")
                            .on_click(cx.listener(|launcher, _, window, cx| {
                                launcher.launch_quick_connect(window, cx);
                            })),
                    )
                    .child(Button::new("qc-save").small().label("Save as PC").on_click(
                        cx.listener(|launcher, _, window, cx| {
                            let addr = launcher.quick_connect_input.read(cx).value().to_string();
                            launcher.quick_connect_open = false;
                            launcher.open_new_computer(Some(addr), window, cx);
                        }),
                    ))
                    .child(
                        Button::new("qc-close")
                            .xsmall()
                            .ghost()
                            .icon(UiIcon::default().path("icons/x.svg"))
                            .on_click(cx.listener(|launcher, _, _, cx| {
                                launcher.quick_connect_open = false;
                                cx.notify();
                            })),
                    )
                    .reveal(("quick-bar", self.nav_seq), 6., 150)
            });

        let problem = self.problem.clone().map(|problem| {
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(cx.theme().danger.opacity(0.12))
                .border_1()
                .border_color(cx.theme().danger.opacity(0.35))
                .text_sm()
                .text_color(cx.theme().danger)
                .child(problem)
                .reveal("problem-in", 4., 130)
        });

        let body: AnyElement = if self.profiles.is_empty() {
            self.render_empty_state(ui, cx).into_any_element()
        } else if visible.is_empty() {
            v_flex()
                .w_full()
                .mt_4()
                .py_12()
                .px_6()
                .items_center()
                .gap_3()
                .rounded_lg()
                .bg(ui.card)
                .border_1()
                .border_color(ui.border)
                .child(
                    UiIcon::default()
                        .path("icons/search.svg")
                        .size(px(24.))
                        .text_color(ui.muted),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(ui.muted)
                        .child("No saved computers match this filter."),
                )
                .when(!self.profile_query.is_empty(), |col| {
                    col.child(
                        Button::new("clear-search")
                            .small()
                            .label("Clear search")
                            .on_click(cx.listener(|launcher, _, window, cx| {
                                launcher.profile_query.clear();
                                launcher
                                    .profile_search
                                    .update(cx, |input, cx| input.set_value("", window, cx));
                                launcher.ensure_selection_visible();
                                cx.notify();
                            })),
                    )
                })
                .reveal(("empty-filter", self.nav_seq), 6., 160)
        } else {
            match self.view_mode {
                ViewMode::Grid => h_flex()
                    .flex_wrap()
                    .items_start()
                    .gap_3()
                    .children(visible.iter().enumerate().map(|(index, profile)| {
                        self.render_pc_card(index, profile, ui, cx)
                            .reveal_staggered(
                                ("pc-card-anim", (self.nav_seq << 16) | index as u64),
                                index,
                                8.,
                                150,
                                24,
                            )
                    }))
                    .into_any_element(),
                ViewMode::List => v_flex()
                    .gap_2()
                    .children(visible.iter().enumerate().map(|(index, profile)| {
                        self.render_pc_row(index, profile, ui, cx).reveal_staggered(
                            ("pc-row-anim", (self.nav_seq << 16) | index as u64),
                            index,
                            6.,
                            140,
                            18,
                        )
                    }))
                    .into_any_element(),
            }
        };

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_5()
            .gap_3p5()
            .child(header)
            .child(search_row)
            .children(quick_bar)
            .children(problem)
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .id("home-scroll")
                        .size_full()
                        .pb_4()
                        .child(body)
                        .overflow_y_scrollbar(),
                ),
            )
            .reveal(("home-pane", self.nav_seq), 5., 150)
    }

    fn render_view_toggle(
        &self,
        ui: UiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let seg = |id: &'static str, icon: &'static str, active: bool, mode: ViewMode| {
            div()
                .id(id)
                .w(px(28.))
                .h(px(26.))
                .rounded_sm()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(active, |el| el.bg(ui.card).text_color(ui.accent))
                .when(!active, |el| el.text_color(ui.muted))
                .hover(move |s| {
                    if active {
                        s.bg(ui.card).text_color(ui.accent)
                    } else {
                        s.bg(ui.nav_hover).text_color(ui.fg)
                    }
                })
                .on_click(cx.listener(move |launcher, _, _, cx| {
                    if launcher.view_mode != mode {
                        launcher.view_mode = mode;
                        launcher.bump_nav();
                        cx.notify();
                    }
                }))
                .child(UiIcon::default().path(icon).size(px(14.)))
        };

        h_flex()
            .h(px(32.))
            .p(px(2.))
            .gap(px(2.))
            .items_center()
            .rounded_md()
            .bg(ui.inset)
            .border_1()
            .border_color(ui.border_strong)
            .child(seg(
                "view-grid",
                "icons/layout-grid.svg",
                self.view_mode == ViewMode::Grid,
                ViewMode::Grid,
            ))
            .child(seg(
                "view-list",
                "icons/list.svg",
                self.view_mode == ViewMode::List,
                ViewMode::List,
            ))
    }

    fn render_empty_state(
        &self,
        ui: UiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let recent = self.recent.clone();

        v_flex()
            .w_full()
            .mt_2()
            .p_8()
            .gap_4()
            .items_center()
            .rounded_xl()
            .bg(ui.card)
            .border_1()
            .border_color(ui.border_strong)
            .child(
                div()
                    .size(px(56.))
                    .rounded_xl()
                    .bg(linear_gradient(
                        135.,
                        linear_color_stop(rgb(0x161618), 0.0),
                        linear_color_stop(rgb(0x09090B), 1.0),
                    ))
                    .border_1()
                    .border_color(ui.accent_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        UiIcon::default()
                            .path("icons/monitor.svg")
                            .size(px(26.))
                            .text_color(ui.accent),
                    ),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_base()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("No saved computers yet"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(ui.muted)
                            .child("Save your work PCs, home lab, or servers here, then double-click any card to connect."),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("empty-add")
                            .primary()
                            .icon(UiIcon::default().path("icons/plus.svg"))
                            .label("Add your first PC")
                            .on_click(cx.listener(|launcher, _, window, cx| {
                                launcher.open_new_computer(None, window, cx);
                            })),
                    )
                    .child(
                        Button::new("empty-quick")
                            .icon(UiIcon::default().path("icons/zap.svg"))
                            .label("Quick Connect")
                            .on_click(cx.listener(|launcher, _, window, cx| {
                                launcher.quick_connect_open = true;
                                launcher
                                    .quick_connect_input
                                    .update(cx, |input, cx| input.focus(window, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("empty-open")
                            .icon(UiIcon::default().path("icons/folder-open.svg"))
                            .label("Open .rdp…")
                            .on_click(cx.listener(|launcher, _, window, cx| {
                                launcher.open_rdp_file(window, cx);
                            })),
                    ),
            )
            .when(!recent.is_empty(), |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .pt_4()
                        .gap_2()
                        .border_t_1()
                        .border_color(ui.border)
                        .child(
                            div()
                                .text_xs()
                                .text_color(ui.muted)
                                .child("Quickly save a recent computer:"),
                        )
                        .child(h_flex().flex_wrap().gap_1p5().children(
                            recent.into_iter().take(5).enumerate().map(|(i, host)| {
                                let addr = host.clone();
                                Button::new(("recent-import", i))
                                    .xsmall()
                                    .icon(UiIcon::default().path("icons/plus.svg"))
                                    .label(host)
                                    .on_click(cx.listener(move |launcher, _, window, cx| {
                                        launcher.open_new_computer(Some(addr.clone()), window, cx);
                                    }))
                            }),
                        )),
                )
            })
    }

    fn render_pc_card(
        &self,
        index: usize,
        profile: &Profile,
        ui: UiPalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mono = cx.theme().mono_font_family.clone();
        let selected = self.selected_profile_id.as_deref() == Some(profile.id.as_str());
        let (dot_color, grad_a, grad_b) = group_colors(&profile.group);
        let thumb = self.thumbnails.get(&profile.id).cloned();
        let card_group: SharedString = format!("pc-card-{index}").into();

        let id_click = profile.id.clone();
        let id_pin = profile.id.clone();
        let id_play = profile.id.clone();
        let id_edit = profile.id.clone();
        let id_dup = profile.id.clone();
        let id_del = profile.id.clone();
        let is_pinned = profile.pinned;
        let reach = self
            .ui_prefs
            .show_reachability
            .then(|| self.reachability.get(&profile.id).copied())
            .flatten();

        let badges: Vec<String> = profile.badges.iter().take(2).cloned().collect();
        let user_text = if profile.username.is_empty() {
            if profile.group.is_empty() {
                "Default login".to_owned()
            } else {
                profile.group.clone()
            }
        } else {
            profile.username.clone()
        };
        let last_used = format_last_used(profile.last_used);

        let fallback_monitor = v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .pb_2p5()
            .child(
                v_flex()
                    .w(px(58.))
                    .h(px(36.))
                    .rounded(px(5.))
                    .bg(rgba(0x09090BAA))
                    .border_1()
                    .border_color(rgba(0xFFFFFF33))
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .h(px(8.))
                            .px_1()
                            .gap(px(2.5))
                            .items_center()
                            .bg(rgba(0xFFFFFF1C))
                            .border_b_1()
                            .border_color(rgba(0xFFFFFF18))
                            .child(div().size(px(3.)).rounded_full().bg(rgb(dot_color)))
                            .child(div().size(px(3.)).rounded_full().bg(rgba(0xFFFFFF55)))
                            .child(div().size(px(3.)).rounded_full().bg(rgba(0xFFFFFF55))),
                    )
                    .child(
                        v_flex()
                            .p_1p5()
                            .gap(px(3.5))
                            .child(
                                div()
                                    .h(px(3.))
                                    .w(px(34.))
                                    .rounded_full()
                                    .bg(rgba(0xFFFFFF38)),
                            )
                            .child(
                                div()
                                    .h(px(3.))
                                    .w(px(22.))
                                    .rounded_full()
                                    .bg(rgba(0xFFFFFF22)),
                            ),
                    ),
            )
            .child(
                div()
                    .mt(px(3.))
                    .w(px(20.))
                    .h(px(3.))
                    .rounded_full()
                    .bg(rgba(0xFFFFFF44)),
            );

        let action_bar = h_flex()
            .absolute()
            .top(px(6.))
            .right(px(6.))
            .gap(px(3.))
            .when(!selected, |bar| {
                bar.opacity(0.0)
                    .group_hover(card_group.clone(), |style| style.opacity(1.0))
            })
            .child(card_icon_btn(
                ("card-pin", index),
                if is_pinned {
                    "icons/pin-off.svg"
                } else {
                    "icons/pin.svg"
                },
                ui.accent_u32,
                ui.on_accent_u32,
                cx.listener(move |launcher, _, _, cx| {
                    cx.stop_propagation();
                    launcher.toggle_pin_profile(&id_pin, cx);
                }),
            ))
            .child(card_icon_btn(
                ("card-play", index),
                "icons/play.svg",
                ui.accent_u32,
                ui.on_accent_u32,
                cx.listener(move |launcher, _, window, cx| {
                    cx.stop_propagation();
                    launcher.connect_profile(&id_play, window, cx);
                }),
            ))
            .child(card_icon_btn(
                ("card-edit", index),
                "icons/pencil.svg",
                ui.accent_u32,
                ui.on_accent_u32,
                cx.listener(move |launcher, _, window, cx| {
                    cx.stop_propagation();
                    launcher.open_edit_profile(&id_edit, window, cx);
                }),
            ))
            .child(card_icon_btn(
                ("card-dup", index),
                "icons/copy.svg",
                ui.accent_u32,
                ui.on_accent_u32,
                cx.listener(move |launcher, _, _, cx| {
                    cx.stop_propagation();
                    launcher.duplicate_profile(&id_dup, cx);
                }),
            ))
            .child(card_icon_btn(
                ("card-del", index),
                "icons/trash.svg",
                0xEF4444,
                0xFFFFFF,
                cx.listener(move |launcher, _, _, cx| {
                    cx.stop_propagation();
                    launcher.delete_profile(&id_del, cx);
                }),
            ));

        let preview = div()
            .relative()
            .w_full()
            .h(px(94.))
            .bg(linear_gradient(
                135.,
                linear_color_stop(rgb(grad_a), 0.0),
                linear_color_stop(rgb(grad_b), 1.0),
            ))
            .border_b_1()
            .border_color(ui.border)
            .overflow_hidden()
            .when_some(thumb, |box_el, image| {
                box_el
                    .child(img(image).size_full().object_fit(ObjectFit::Cover))
                    .child(div().absolute().inset_0().bg(linear_gradient(
                        180.,
                        linear_color_stop(rgba(0x0B0F1900), 0.45),
                        linear_color_stop(rgba(0x0B0F19B8), 1.0),
                    )))
            })
            .when(!self.thumbnails.contains_key(&profile.id), |box_el| {
                box_el.child(fallback_monitor)
            })
            .when(is_pinned, |box_el| {
                box_el.child(
                    div()
                        .absolute()
                        .top(px(6.))
                        .left(px(6.))
                        .size(px(22.))
                        .rounded(px(5.))
                        .bg(rgba(0x09090BD6))
                        .border_1()
                        .border_color(ui.accent_border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            UiIcon::default()
                                .path("icons/pin.svg")
                                .size(px(11.))
                                .text_color(ui.accent),
                        ),
                )
            })
            .child(action_bar)
            .when(!badges.is_empty(), |box_el| {
                box_el.child(
                    h_flex()
                        .absolute()
                        .bottom(px(6.))
                        .left(px(6.))
                        .gap_1()
                        .children(badges.into_iter().map(|badge| {
                            div()
                                .px_1p5()
                                .py(px(1.5))
                                .rounded(px(4.))
                                .bg(rgba(0x09090BD6))
                                .border_1()
                                .border_color(rgba(0xFFFFFF24))
                                .text_size(px(10.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(0xE2E8F0))
                                .child(badge)
                        })),
                )
            });

        v_flex()
            .id(("pc-card", index))
            .group(card_group)
            .w(px(CARD_WIDTH))
            .flex_none()
            .rounded_lg()
            .overflow_hidden()
            .bg(ui.card)
            .border_1()
            .border_color(if selected {
                ui.accent
            } else {
                ui.border_strong
            })
            .cursor_pointer()
            .hover(move |style| style.bg(ui.card_hover).border_color(ui.accent_border))
            .on_click(
                cx.listener(move |launcher, event: &gpui::ClickEvent, window, cx| {
                    launcher.selected_profile_id = Some(id_click.clone());
                    window.focus(&launcher.home_focus, cx);
                    if event.click_count() == 2 {
                        launcher.connect_profile(&id_click, window, cx);
                    } else {
                        cx.notify();
                    }
                }),
            )
            .child(preview)
            .child(
                v_flex()
                    .px_3()
                    .py_2p5()
                    .gap(px(2.))
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .when_some(reach, |row, status| row.child(reachability_dot(status, ui)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(profile.name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family(mono)
                            .text_color(ui.muted)
                            .truncate()
                            .child(profile.address.clone()),
                    )
                    .when(!profile.notes.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(11.))
                                .text_color(ui.muted.opacity(0.9))
                                .truncate()
                                .child(profile.notes.clone()),
                        )
                    })
                    .child(
                        h_flex()
                            .pt_1p5()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .text_size(px(11.))
                            .text_color(ui.muted)
                            .child(div().flex_1().min_w_0().truncate().child(user_text))
                            .child(div().flex_none().child(last_used)),
                    ),
            )
    }

    fn render_pc_row(
        &self,
        index: usize,
        profile: &Profile,
        ui: UiPalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mono = cx.theme().mono_font_family.clone();
        let selected = self.selected_profile_id.as_deref() == Some(profile.id.as_str());
        let (dot_color, grad_a, grad_b) = group_colors(&profile.group);
        let thumb = self.thumbnails.get(&profile.id).cloned();

        let id_click = profile.id.clone();
        let id_pin = profile.id.clone();
        let id_play = profile.id.clone();
        let id_edit = profile.id.clone();
        let id_del = profile.id.clone();
        let is_pinned = profile.pinned;
        let reach = self
            .ui_prefs
            .show_reachability
            .then(|| self.reachability.get(&profile.id).copied())
            .flatten();

        h_flex()
            .id(("pc-row", index))
            .w_full()
            .px_3()
            .py_2p5()
            .gap_3()
            .items_center()
            .rounded_lg()
            .bg(if selected { ui.card_hover } else { ui.card })
            .border_1()
            .border_color(if selected {
                ui.accent
            } else {
                ui.border_strong
            })
            .cursor_pointer()
            .hover(move |style| style.bg(ui.card_hover).border_color(ui.accent_border))
            .on_click(
                cx.listener(move |launcher, event: &gpui::ClickEvent, window, cx| {
                    launcher.selected_profile_id = Some(id_click.clone());
                    window.focus(&launcher.home_focus, cx);
                    if event.click_count() == 2 {
                        launcher.connect_profile(&id_click, window, cx);
                    } else {
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .w(px(40.))
                    .h(px(28.))
                    .flex_none()
                    .rounded(px(5.))
                    .overflow_hidden()
                    .bg(linear_gradient(
                        135.,
                        linear_color_stop(rgb(grad_a), 0.0),
                        linear_color_stop(rgb(grad_b), 1.0),
                    ))
                    .border_1()
                    .border_color(ui.border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(thumb, |el, image| {
                        el.child(img(image).size_full().object_fit(ObjectFit::Cover))
                    })
                    .when(!self.thumbnails.contains_key(&profile.id), |el| {
                        el.child(
                            UiIcon::default()
                                .path("icons/monitor.svg")
                                .size(px(14.))
                                .text_color(rgb(dot_color)),
                        )
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .when_some(reach, |row, status| row.child(reachability_dot(status, ui)))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(profile.name.clone()),
                            )
                            .when(!profile.group.is_empty(), |row| {
                                row.child(
                                    div()
                                        .px_1p5()
                                        .py(px(1.))
                                        .rounded_sm()
                                        .bg(ui.inset)
                                        .border_1()
                                        .border_color(ui.border)
                                        .text_size(px(10.))
                                        .text_color(ui.muted)
                                        .child(profile.group.clone()),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(mono)
                                    .text_color(ui.muted)
                                    .truncate()
                                    .child(profile.address.clone()),
                            )
                            .when(!profile.notes.is_empty(), |row| {
                                row.child(
                                    div()
                                        .text_xs()
                                        .text_color(ui.muted.opacity(0.85))
                                        .truncate()
                                        .child(format!("- {}", profile.notes)),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .w(px(110.))
                    .flex_none()
                    .text_xs()
                    .text_color(ui.muted)
                    .truncate()
                    .child(profile.username.clone()),
            )
            .child(
                div()
                    .w(px(62.))
                    .flex_none()
                    .text_xs()
                    .text_color(ui.muted)
                    .child(format_last_used(profile.last_used)),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .flex_none()
                    .child(
                        Button::new(("row-pin", index))
                            .xsmall()
                            .ghost()
                            .icon(
                                UiIcon::default()
                                    .path(if is_pinned {
                                        "icons/pin-off.svg"
                                    } else {
                                        "icons/pin.svg"
                                    })
                                    .text_color(if is_pinned { ui.accent } else { ui.muted }),
                            )
                            .on_click(cx.listener(move |launcher, _, _, cx| {
                                cx.stop_propagation();
                                launcher.toggle_pin_profile(&id_pin, cx);
                            })),
                    )
                    .child(
                        Button::new(("row-edit", index))
                            .xsmall()
                            .label("Edit")
                            .on_click(cx.listener(move |launcher, _, window, cx| {
                                cx.stop_propagation();
                                launcher.open_edit_profile(&id_edit, window, cx);
                            })),
                    )
                    .child(
                        Button::new(("row-connect", index))
                            .xsmall()
                            .primary()
                            .label("Connect")
                            .on_click(cx.listener(move |launcher, _, window, cx| {
                                cx.stop_propagation();
                                launcher.connect_profile(&id_play, window, cx);
                            })),
                    )
                    .child(
                        Button::new(("row-del", index))
                            .xsmall()
                            .ghost()
                            .icon(UiIcon::default().path("icons/trash.svg"))
                            .on_click(cx.listener(move |launcher, _, _, cx| {
                                cx.stop_propagation();
                                launcher.delete_profile(&id_del, cx);
                            })),
                    ),
            )
    }

    // ---- Computer Settings Editor Screen (Same shell + unified header & cards) ----

    fn render_editor_pane(&self, ui: UiPalette, cx: &mut Context<Self>) -> AnyElement {
        let file = self
            .file
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        let changed = self.settings.file.to_bytes() != self.saved;

        let (title_text, subtitle_text) = if let Some(ref file) = file {
            (
                file.clone(),
                "Connection file: save to your library or connect directly".to_owned(),
            )
        } else if self.editing_profile_id.is_some() {
            let name = self.profile_name.read(cx).value().to_string();
            (
                if name.trim().is_empty() {
                    "Edit Computer".to_owned()
                } else {
                    name
                },
                "Update connection, display, redirection, and security settings".to_owned(),
            )
        } else {
            (
                "Add Computer".to_owned(),
                "Save a reusable remote computer profile to your library".to_owned(),
            )
        };

        let back_btn = Button::new("editor-back")
            .small()
            .icon(UiIcon::default().path("icons/arrow-left.svg"))
            .on_click(cx.listener(|launcher, _, window, cx| {
                let filter = launcher.filter.clone();
                launcher.navigate_home(filter, window, cx);
            }))
            .into_any_element();

        let header = workspace_header(
            Some(back_btn),
            title_text,
            subtitle_text,
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    Button::new("editor-save-profile")
                        .label(if self.file.is_some() {
                            "Save to Library"
                        } else {
                            "Save"
                        })
                        .on_click(cx.listener(|launcher, _, _, cx| {
                            launcher.file = None;
                            launcher.save_editor_profile(cx);
                        })),
                )
                .child(
                    Button::new("editor-connect")
                        .primary()
                        .icon(UiIcon::default().path("icons/play.svg"))
                        .label(if self.file.is_some() {
                            "Connect"
                        } else {
                            "Save & Connect"
                        })
                        .on_click(cx.listener(|launcher, _, window, cx| {
                            launcher.connect_from_editor(window, cx);
                        })),
                )
                .into_any_element(),
            ui,
        );

        let identity_card = v_flex()
            .p_3p5()
            .gap_2p5()
            .rounded_lg()
            .bg(ui.card)
            .border_1()
            .border_color(ui.border_strong)
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(ui.muted)
                                    .child("Computer address"),
                            )
                            .child(Input::new(&self.computer)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().text_xs().text_color(ui.muted).child("Display name"))
                            .child(Input::new(&self.profile_name)),
                    )
                    .child(
                        v_flex()
                            .w(px(148.))
                            .flex_none()
                            .gap_1()
                            .child(div().text_xs().text_color(ui.muted).child("Group"))
                            .child(Input::new(&self.profile_group)),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().text_xs().text_color(ui.muted).child("Notes"))
                            .child(Input::new(&self.profile_notes).small()),
                    )
                    .child(
                        v_flex()
                            .w(px(210.))
                            .flex_none()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(ui.muted)
                                    .child("Wake-on-LAN MAC"),
                            )
                            .child(Input::new(&self.profile_mac).small()),
                    ),
            )
            .reveal(("editor-id", self.nav_seq), 5., 140);

        let problem = self.problem.clone().map(|problem| {
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(cx.theme().danger.opacity(0.12))
                .border_1()
                .border_color(cx.theme().danger.opacity(0.35))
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
                if *page == 3 {
                    launcher.local_drives = crate::drives::list_drives();
                } else if *page == PAGES.len() - 1 {
                    launcher.refresh_security_data();
                }
                cx.notify();
            }))
            .children(PAGES.iter().map(|(title, _)| Tab::new().label(*title)));

        let settings_card = v_flex()
            .flex_1()
            .min_h_0()
            .rounded_lg()
            .bg(ui.card)
            .border_1()
            .border_color(ui.border_strong)
            .overflow_hidden()
            .child(
                div()
                    .px_3p5()
                    .pt_1p5()
                    .border_b_1()
                    .border_color(ui.border)
                    .child(tabs),
            )
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .id(("page", self.page))
                        .size_full()
                        .p_4()
                        .gap_3()
                        .children(self.controls(cx))
                        .overflow_y_scrollbar()
                        .reveal(("tab-in", self.page), 6., 150),
                ),
            );

        let editing_id_dup = self.editing_profile_id.clone();
        let editing_id_del = self.editing_profile_id.clone();
        let footer = h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .when(file.is_some(), |row| {
                        row.child(
                            Button::new("save-rdp")
                                .small()
                                .label("Save .rdp")
                                .disabled(!changed)
                                .on_click(cx.listener(|launcher, _, _, cx| {
                                    launcher.save_rdp_file(false, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("save-rdp-as")
                            .small()
                            .label("Export .rdp…")
                            .on_click(cx.listener(|launcher, _, _, cx| {
                                launcher.save_rdp_file(true, cx);
                            })),
                    )
                    .when_some(file, |row, file| {
                        row.child(div().text_xs().text_color(ui.muted).truncate().child(
                            if changed {
                                format!("Unsaved: {file}")
                            } else {
                                file
                            },
                        ))
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .when_some(editing_id_dup, |row, id| {
                        row.child(
                            Button::new("editor-duplicate")
                                .small()
                                .icon(UiIcon::default().path("icons/copy.svg"))
                                .label("Duplicate")
                                .on_click(cx.listener(move |launcher, _, _, cx| {
                                    launcher.duplicate_profile(&id, cx);
                                })),
                        )
                    })
                    .when_some(editing_id_del, |row, id| {
                        row.child(
                            Button::new("editor-delete")
                                .small()
                                .danger()
                                .icon(UiIcon::default().path("icons/trash.svg"))
                                .label("Delete")
                                .on_click(cx.listener(move |launcher, _, _, cx| {
                                    launcher.delete_profile(&id, cx);
                                })),
                        )
                    }),
            );

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_5()
            .gap_3p5()
            .child(header)
            .child(identity_card)
            .children(problem)
            .child(settings_card)
            .child(footer)
            .slide_in_x(("editor-pane", self.nav_seq), 10., 160)
    }

    // ---- Settings & Security Screen (Same shell + unified section cards) ----

    fn render_settings_pane(&self, ui: UiPalette, cx: &mut Context<Self>) -> AnyElement {
        let mono = cx.theme().mono_font_family.clone();
        let theme_cfg = crate::theme::load_config();
        let active_mode = theme_cfg.mode.clone();
        let active_custom_hex = theme_cfg.accent.clone();

        let header = workspace_header(
            None,
            "Settings & Security".to_owned(),
            "Customize theme, manage your library, and review saved logins and certificates"
                .to_owned(),
            div().into_any_element(),
            ui,
        );

        let problem = self.problem.clone().map(|problem| {
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(cx.theme().danger.opacity(0.12))
                .border_1()
                .border_color(cx.theme().danger.opacity(0.35))
                .text_sm()
                .text_color(cx.theme().danger)
                .child(problem)
                .reveal("settings-problem", 3., 130)
        });

        let mode_segment = h_flex()
            .h(px(32.))
            .p(px(2.))
            .gap(px(2.))
            .items_center()
            .rounded_md()
            .bg(ui.inset)
            .border_1()
            .border_color(ui.border_strong)
            .children(
                crate::theme::MODES
                    .iter()
                    .enumerate()
                    .map(|(i, &(id, label))| {
                        let is_active = active_mode == id;
                        let icon = match id {
                            "dark" => "icons/moon.svg",
                            "light" => "icons/sun.svg",
                            _ => "icons/sun-moon.svg",
                        };
                        h_flex()
                            .id(("theme-mode", i))
                            .h(px(26.))
                            .px_2p5()
                            .gap_1p5()
                            .items_center()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_xs()
                            .font_weight(if is_active {
                                gpui::FontWeight::SEMIBOLD
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .when(is_active, |el| el.bg(ui.card).text_color(ui.accent))
                            .when(!is_active, |el| el.text_color(ui.muted))
                            .hover(move |s| {
                                if is_active {
                                    s.bg(ui.card).text_color(ui.accent)
                                } else {
                                    s.bg(ui.nav_hover).text_color(ui.fg)
                                }
                            })
                            .on_click(cx.listener(move |launcher, _, window, cx| {
                                launcher.set_theme_mode(id, window, cx);
                            }))
                            .child(UiIcon::default().path(icon).size(px(12.)))
                            .child(label)
                    }),
            );

        let swatches = h_flex().gap_2().flex_wrap().items_center().children(
            crate::theme::SWATCHES
                .iter()
                .enumerate()
                .map(|(i, &(_name, hex, color))| {
                    let is_active = active_custom_hex
                        .as_deref()
                        .is_some_and(|h| h.eq_ignore_ascii_case(hex))
                        || (active_custom_hex.is_none() && ui.accent_u32 == color);
                    div()
                        .id(("accent-swatch", i))
                        .size(px(24.))
                        .rounded_full()
                        .bg(rgb(color))
                        .border_2()
                        .border_color(if is_active {
                            ui.fg
                        } else {
                            gpui::transparent_black()
                        })
                        .cursor_pointer()
                        .hover(move |s| s.border_color(ui.fg))
                        .on_click(cx.listener(move |launcher, _, window, cx| {
                            launcher.select_accent_swatch(hex, window, cx);
                        }))
                }),
        );

        let appearance_card = section_card(
            "Appearance & Home",
            "Override Light/Dark mode, pick an accent color swatch, or enter any hex color",
            ui,
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .gap_4()
                        .items_center()
                        .child(
                            div()
                                .w(px(140.))
                                .flex_none()
                                .text_sm()
                                .child("Appearance mode"),
                        )
                        .child(mode_segment),
                )
                .child(
                    h_flex()
                        .gap_4()
                        .items_center()
                        .child(
                            div()
                                .w(px(140.))
                                .flex_none()
                                .text_sm()
                                .child("Accent preset"),
                        )
                        .child(div().w(px(220.)).child(Select::new(&self.theme_select))),
                )
                .child(
                    h_flex()
                        .gap_4()
                        .items_center()
                        .child(
                            div()
                                .w(px(140.))
                                .flex_none()
                                .text_sm()
                                .child("Quick swatches"),
                        )
                        .child(swatches),
                )
                .child(
                    h_flex()
                        .gap_4()
                        .items_center()
                        .child(
                            div()
                                .w(px(140.))
                                .flex_none()
                                .text_sm()
                                .child("Custom hex color"),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .w(px(130.))
                                        .child(Input::new(&self.theme_hex_input).small()),
                                )
                                .child(
                                    Button::new("apply-hex")
                                        .small()
                                        .primary()
                                        .label("Apply")
                                        .on_click(cx.listener(|launcher, _, window, cx| {
                                            launcher.apply_custom_accent_hex(window, cx);
                                        })),
                                )
                                .when(active_custom_hex.is_some(), |row| {
                                    row.child(
                                        Button::new("reset-hex").small().label("Reset").on_click(
                                            cx.listener(|launcher, _, window, cx| {
                                                launcher.reset_custom_accent(window, cx);
                                            }),
                                        ),
                                    )
                                }),
                        ),
                )
                .child(
                    div().pt_1().border_t_1().border_color(ui.border).child(
                        Switch::new("show-reachability")
                            .label("Show live reachability dots on computer cards")
                            .checked(self.ui_prefs.show_reachability)
                            .on_change(cx.listener(|launcher, on: &bool, _, cx| {
                                launcher.ui_prefs.show_reachability = *on;
                                launcher.ui_prefs.save();
                                if *on {
                                    launcher.probe_reachability(cx);
                                } else {
                                    launcher.reachability.clear();
                                }
                                cx.notify();
                            })),
                    ),
                )
                .child(
                    div()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(ui.inset)
                        .border_1()
                        .border_color(ui.border)
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(ui.muted)
                        .child(format!(
                            "Theme file: {}",
                            crate::theme::config_path().display()
                        )),
                )
                .into_any_element(),
        )
        .reveal_staggered(("set-card", (self.nav_seq << 8) | 0), 0, 8., 150, 26);

        let library_card = section_card(
            "Library Import & Backup",
            "Bulk-import a folder of .rdp files or back up your saved computers (passwords are never exported)",
            ui,
            v_flex()
                .gap_2p5()
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("import-rdp-folder")
                                .small()
                                .icon(UiIcon::default().path("icons/folder-input.svg"))
                                .label("Import .rdp folder…")
                                .on_click(cx.listener(|launcher, _, window, cx| {
                                    launcher.import_rdp_folder(window, cx);
                                })),
                        )
                        .child(
                            Button::new("export-backup")
                                .small()
                                .icon(UiIcon::default().path("icons/upload.svg"))
                                .label("Export backup…")
                                .disabled(self.profiles.is_empty())
                                .on_click(cx.listener(|launcher, _, _, cx| {
                                    launcher.export_library_backup(cx);
                                })),
                        )
                        .child(
                            Button::new("import-backup")
                                .small()
                                .icon(UiIcon::default().path("icons/download.svg"))
                                .label("Import backup…")
                                .on_click(cx.listener(|launcher, _, window, cx| {
                                    launcher.import_library_backup(window, cx);
                                })),
                        ),
                )
                .when_some(self.library_status.clone(), |col, status| {
                    col.child(
                        div()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(ui.accent_soft)
                            .border_1()
                            .border_color(ui.accent_border)
                            .text_xs()
                            .text_color(ui.fg)
                            .child(status),
                    )
                })
                .into_any_element(),
        )
        .reveal_staggered(("set-card", (self.nav_seq << 8) | 1), 1, 8., 150, 26);

        let logins_card = section_card(
            "Saved Logins",
            "Credentials stored in Windows Credential Manager",
            ui,
            v_flex()
                .gap_1p5()
                .when(self.saved_logins.is_empty(), |col| {
                    col.child(
                        div()
                            .text_xs()
                            .text_color(ui.muted)
                            .child("No saved logins yet."),
                    )
                })
                .children(self.saved_logins.iter().enumerate().map(|(index, entry)| {
                    let kind = entry.kind;
                    let host = entry.host.clone();
                    let kind_label = match kind {
                        Kind::Computer => "Computer",
                        Kind::Gateway => "Gateway",
                    };
                    h_flex()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(ui.inset)
                        .border_1()
                        .border_color(ui.border)
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .truncate()
                                        .child(entry.host.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(ui.muted)
                                        .truncate()
                                        .child(format!("{} · {kind_label}", entry.user)),
                                ),
                        )
                        .child(
                            Button::new(("forget-login", index))
                                .xsmall()
                                .label("Forget")
                                .on_click(cx.listener(move |launcher, _, _, cx| {
                                    if let Err(error) = credentials::delete(kind, &host) {
                                        launcher.problem = Some(format!("{error}").into());
                                    }
                                    launcher.refresh_security_data();
                                    cx.notify();
                                })),
                        )
                }))
                .into_any_element(),
        )
        .reveal_staggered(("set-card", (self.nav_seq << 8) | 2), 2, 8., 150, 26);

        let certs_card =
            section_card(
                "Pinned Server Certificates",
                "Hosts whose self-signed or private CA certificates you trusted",
                ui,
                v_flex()
                    .gap_1p5()
                    .when(self.trusted_hosts.is_empty(), |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(ui.muted)
                                .child("No pinned certificates."),
                        )
                    })
                    .children(self.trusted_hosts.iter().enumerate().map(
                        |(index, (endpoint, pin))| {
                            let ep = endpoint.clone();
                            let short: String = pin.chars().take(20).collect();
                            h_flex()
                                .px_3()
                                .py_2()
                                .rounded_md()
                                .bg(ui.inset)
                                .border_1()
                                .border_color(ui.border)
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .truncate()
                                                .child(endpoint.clone()),
                                        )
                                        .child(
                                            div()
                                                .font_family(mono.clone())
                                                .text_xs()
                                                .text_color(ui.muted)
                                                .truncate()
                                                .child(format!("SHA-256 {short}…")),
                                        ),
                                )
                                .child(
                                    Button::new(("revoke-cert", index))
                                        .xsmall()
                                        .label("Revoke")
                                        .on_click(cx.listener(move |launcher, _, _, cx| {
                                            let path = win::data_directory().join("known_hosts");
                                            if let Ok(mut store) = TrustStore::load(path) {
                                                let _ = store.remove(&ep);
                                            }
                                            launcher.refresh_security_data();
                                            cx.notify();
                                        })),
                                )
                        },
                    ))
                    .into_any_element(),
            )
            .reveal_staggered(("set-card", (self.nav_seq << 8) | 3), 3, 8., 150, 26);

        let approvals_card = section_card(
            "Approved .rdp Files",
            "External connection files approved to launch without re-confirming redirections",
            ui,
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(ui.muted)
                        .child(format!("Approved files: {}", self.approved_count)),
                )
                .when(self.approved_count > 0, |row| {
                    row.child(
                        Button::new("clear-approvals")
                            .small()
                            .label("Clear approvals")
                            .on_click(cx.listener(|launcher, _, _, cx| {
                                let path = win::data_directory().join("approved_files");
                                if let Ok(mut store) = TrustStore::load(path) {
                                    let _ = store.clear();
                                }
                                launcher.refresh_security_data();
                                cx.notify();
                            })),
                    )
                })
                .into_any_element(),
        )
        .reveal_staggered(("set-card", (self.nav_seq << 8) | 4), 4, 8., 150, 26);

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_5()
            .gap_4()
            .child(header)
            .children(problem)
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .id("settings-scroll")
                        .size_full()
                        .pb_4()
                        .gap_3p5()
                        .child(appearance_card)
                        .child(library_card)
                        .child(logins_card)
                        .child(certs_card)
                        .child(approvals_card)
                        .overflow_y_scrollbar(),
                ),
            )
            .reveal(("settings-pane", self.nav_seq), 5., 150)
    }

    // ---- Updates Screen (Same shell + unified section cards) ----

    fn render_updates_pane(&self, ui: UiPalette, cx: &mut Context<Self>) -> AnyElement {
        let u = &self.updates;
        let disabled = u.busy() || u.ready || u.leader.is_none();
        let channel = if win::IS_DEV {
            "Dev"
        } else if u.prefs.nightly {
            "Nightly"
        } else {
            "Stable"
        };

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
                .into_any_element()
        } else if u.available.is_some() {
            Button::new("download-update")
                .primary()
                .label("Download")
                .disabled(disabled)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.updates.download();
                    cx.notify();
                }))
                .into_any_element()
        } else {
            Button::new("check-updates")
                .primary()
                .icon(UiIcon::default().path("icons/refresh-cw.svg"))
                .label("Check now")
                .disabled(disabled)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.updates.check();
                    cx.notify();
                }))
                .into_any_element()
        };

        let header = workspace_header(
            None,
            "Updates".to_owned(),
            format!(
                "{} {} · {channel} channel",
                win::APP_NAME,
                crate::updates::VERSION
            ),
            action,
            ui,
        );

        let status_card = section_card(
            "Version & Status",
            "Signed updates verified with Ed25519 before installation",
            ui,
            v_flex()
                .gap_3()
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(div().text_sm().child(u.status.clone()))
                        .child(
                            div()
                                .px_2()
                                .py(px(2.))
                                .rounded_full()
                                .bg(ui.accent_soft)
                                .border_1()
                                .border_color(ui.accent_border)
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(ui.accent)
                                .child(format!("v{} · {channel}", crate::updates::VERSION)),
                        ),
                )
                .when_some(u.progress, |col, p| {
                    col.child(
                        v_flex()
                            .gap_1()
                            .child(div().text_xs().text_color(ui.muted).child(format!("{p}%")))
                            .child(
                                div()
                                    .h(px(6.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(ui.inset)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(p as f32 / 100.))
                                            .bg(ui.accent),
                                    ),
                            ),
                    )
                })
                .into_any_element(),
        )
        .reveal_staggered(("upd-card", (self.nav_seq << 8) | 0), 0, 8., 150, 26);

        let prefs_card = section_card(
            "Preferences",
            "Choose which release channel to track and whether to check in the background",
            ui,
            v_flex()
                .gap_3()
                .child(
                    Switch::new("background-updates")
                        .label("Run in background and notify when updates are available (every 15 min)")
                        .checked(u.prefs.background_updates)
                        .disabled(disabled)
                        .on_change(cx.listener(|this, value: &bool, _, cx| {
                            let mut p = this.updates.prefs;
                            p.background_updates = *value;
                            this.updates.configure(p);
                            cx.notify();
                        })),
                )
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
                )
                .into_any_element(),
        )
        .reveal_staggered(("upd-card", (self.nav_seq << 8) | 1), 1, 8., 150, 26);

        let notes_card = (!u.notes.is_empty()).then(|| {
            section_card(
                "Release Notes",
                "Changes included in the available update",
                ui,
                div().text_sm().child(u.notes.clone()).into_any_element(),
            )
            .reveal_staggered(("upd-card", (self.nav_seq << 8) | 2), 2, 8., 150, 26)
        });

        let about_card = section_card(
            "About",
            "License and attribution",
            ui,
            v_flex()
                .gap_1()
                .text_xs()
                .text_color(ui.muted)
                .child("Independent software, unaffiliated with Microsoft, the Rust Foundation or the Rust Project.")
                .child("Apache 2.0 · Third-party notices are in the installation folder.")
                .into_any_element(),
        )
        .reveal_staggered(("upd-card", (self.nav_seq << 8) | 3), 3, 8., 150, 26);

        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_5()
            .gap_4()
            .child(header)
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .id("update-scroll")
                        .size_full()
                        .pb_4()
                        .gap_3p5()
                        .child(status_card)
                        .child(prefs_card)
                        .children(notes_card)
                        .child(about_card)
                        .overflow_y_scrollbar(),
                ),
            )
            .reveal(("updates-pane", self.nav_seq), 5., 150)
    }

    // ---- Shared Editor Controls ----

    fn control(&self, control: &'static Control, cx: &mut Context<Self>) -> AnyElement {
        let labeled = |label: &'static str, field: AnyElement| {
            h_flex()
                .gap_4()
                .items_center()
                .child(div().w(px(150.)).flex_none().text_sm().child(label))
                .child(div().flex_1().min_w_0().child(field))
                .into_any_element()
        };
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
                    .items_center()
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
            Control::Drives { key } => self.drives_picker(key, cx).into_any_element(),
            Control::Heading(text) => heading(text, cx).into_any_element(),
        }
    }

    fn drives_picker(&self, key: &'static str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let selection = DriveSelection::parse(self.settings.text(key));
        let all_checked = selection.all;
        let dyn_checked = selection.dynamic;
        let mut column = v_flex()
            .gap_2()
            .child(
                Switch::new("drives-all")
                    .label("All drives (*)")
                    .checked(all_checked)
                    .on_change(cx.listener(move |launcher, on: &bool, _, cx| {
                        let mut sel = DriveSelection::parse(launcher.settings.text(key));
                        sel.all = *on;
                        launcher.settings.set_text(key, &sel.to_rdp_value());
                        cx.notify();
                    })),
            )
            .child(
                Switch::new("drives-dynamic")
                    .label("Drives plugged in later (DynamicDrives)")
                    .checked(dyn_checked)
                    .on_change(cx.listener(move |launcher, on: &bool, _, cx| {
                        let mut sel = DriveSelection::parse(launcher.settings.text(key));
                        sel.dynamic = *on;
                        launcher.settings.set_text(key, &sel.to_rdp_value());
                        cx.notify();
                    })),
            );
        if !self.local_drives.is_empty() {
            let items = self.local_drives.iter().map(|drive| {
                let letter = drive.letter;
                let checked = selection.all || selection.letters.contains(&letter);
                Checkbox::new(("drive", usize::from(letter as u8)))
                    .label(drive.display_name())
                    .checked(checked)
                    .disabled(all_checked)
                    .on_change(cx.listener(move |launcher, on: &bool, _, cx| {
                        let mut sel = DriveSelection::parse(launcher.settings.text(key));
                        sel.toggle_letter(letter, *on);
                        launcher.settings.set_text(key, &sel.to_rdp_value());
                        cx.notify();
                    }))
            });
            column = column.child(v_flex().pl_1().gap_1p5().children(items));
        }
        column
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
}

fn workspace_header(
    leading: Option<AnyElement>,
    title: String,
    subtitle: String,
    actions: AnyElement,
    ui: UiPalette,
) -> gpui::Div {
    h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2p5()
                .children(leading)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(ui.muted)
                                .truncate()
                                .child(subtitle),
                        ),
                ),
        )
        .child(div().flex_none().child(actions))
}

fn section_card(
    title: &'static str,
    subtitle: &'static str,
    ui: UiPalette,
    content: AnyElement,
) -> gpui::Div {
    v_flex()
        .w_full()
        .p_4()
        .gap_3()
        .rounded_lg()
        .bg(ui.card)
        .border_1()
        .border_color(ui.border_strong)
        .child(
            v_flex()
                .gap(px(1.))
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(div().text_xs().text_color(ui.muted).child(subtitle)),
        )
        .child(content)
}

fn reachability_dot(status: Reachability, ui: UiPalette) -> gpui::Div {
    let color = match status {
        Reachability::Online => rgb(0x34D399).into(),
        Reachability::Offline => ui.muted.opacity(0.45),
        Reachability::Checking => ui.muted.opacity(0.25),
    };
    div().size(px(7.)).flex_none().rounded_full().bg(color)
}

fn card_icon_btn(
    id: (&'static str, usize),
    icon_path: &'static str,
    hover_bg: u32,
    hover_fg: u32,
    on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(24.))
        .rounded(px(5.))
        .bg(rgba(0x09090BD6))
        .border_1()
        .border_color(rgba(0xFFFFFF29))
        .text_color(rgb(0xF8FAFC))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |style| {
            style
                .bg(rgb(hover_bg))
                .border_color(rgb(hover_bg))
                .text_color(rgb(hover_fg))
        })
        .on_click(on_click)
        .child(UiIcon::default().path(icon_path).size(px(12.)))
}

fn sidebar_label(text: &'static str, ui: UiPalette) -> gpui::Div {
    div()
        .px_2p5()
        .pb_1()
        .text_size(px(10.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(ui.muted.opacity(0.8))
        .child(text)
}

fn heading(text: &'static str, cx: &App) -> gpui::Div {
    div()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = UiPalette::current(cx);
        let workspace: AnyElement = match self.screen {
            Screen::Home => self.render_home_pane(ui, cx),
            Screen::Editor => self.render_editor_pane(ui, cx),
            Screen::Settings => self.render_settings_pane(ui, cx),
            Screen::Updates => self.render_updates_pane(ui, cx),
        };

        v_flex()
            .size_full()
            .track_focus(&self.home_focus)
            .on_key_down(cx.listener(Self::on_home_key_down))
            .bg(ui.canvas)
            .text_color(ui.fg)
            .child(title::bar(true, window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .size_full()
                    .border_t_1()
                    .border_color(ui.border)
                    .child(self.render_sidebar(ui, cx))
                    .child(workspace),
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
                | Control::Text { key, .. }
                | Control::Drives { key } => &[key],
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
