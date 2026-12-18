//! The connection bar of a full-screen session.
//!
//! It can be dragged to every side of the screen, or shrunk to a small button. Where it was put is
//! remembered for all sessions.

use crate::motion;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{HBRUSH, MapWindowPoints};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetClientRect, HWND_TOP, IDC_ARROW, KillTimer, LoadCursorW,
    MA_NOACTIVATE, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SendMessageW, SetTimer, SetWindowPos,
    ShowWindow, WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_TIMER, WS_CHILD, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};
use windows::core::w;

use crate::paint::{Align, Area, DANGER, Glyph, Painter, Theme, WHITE};
use crate::place::{Edge, Place};
use crate::win::{Class, attach, attached, create_window, detach, scale};

/// What the session does when a button of the bar or of the title bar is clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Command {
    SendCtrlAltDel,
    TypeClipboard,
    Screenshot,
    ToggleSmartSizing,
    Reconnect,
    Minimize,
    FullScreen,
    Window,
    Close,
}

impl Command {
    pub fn from_index(index: usize) -> Option<Self> {
        [
            Self::SendCtrlAltDel,
            Self::TypeClipboard,
            Self::Screenshot,
            Self::ToggleSmartSizing,
            Self::Reconnect,
            Self::Minimize,
            Self::FullScreen,
            Self::Window,
            Self::Close,
        ]
        .into_iter()
        .find(|command| *command as usize == index)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Item {
    /// The program's icon. Like the title, it is a handle for dragging.
    Logo,
    Title,
    Network,
    Rates,
    Pin,
    Command(Command),
}

impl Item {
    fn is_handle(self) -> bool {
        matches!(self, Self::Logo | Self::Title)
    }
}

// Keep the same actions in the popup and the full bar.
const ACTIONS: [Item; 9] = [
    Item::Command(Command::SendCtrlAltDel),
    Item::Command(Command::TypeClipboard),
    Item::Command(Command::Screenshot),
    Item::Command(Command::ToggleSmartSizing),
    Item::Command(Command::Reconnect),
    Item::Pin,
    Item::Command(Command::Minimize),
    Item::Command(Command::Window),
    Item::Command(Command::Close),
];

const THICKNESS: f32 = 40.0;
const PADDING: f32 = 4.0;
const BUTTON: f32 = THICKNESS - 2.0 * PADDING;
const RADIUS: f32 = 10.0;
const MAX_TITLE: f32 = 260.0;
const TITLE_SIZE: f32 = 13.0;
const MARGIN: i32 = 8;
const SNAP: i32 = 24;
/// A press that moves less than this is a click.
const DRAG_START: i32 = 4;
/// How visible the small button is while nobody needs it.
const FAINT: u8 = 150;

const TIMER_MOTION: usize = 2;
const TIMER_HIDE: usize = 1;
const TIMER_TOOLTIP: usize = 3;
const LINGER_MS: u32 = 600;
const TOOLTIP_DELAY_MS: u32 = 280;
const TOOLTIP_TEXT_SIZE: f32 = 12.0;
const TOOLTIP_PAD_X: f32 = 10.0;
const TOOLTIP_HEIGHT: f32 = 28.0;
const TOOLTIP_RADIUS: f32 = 6.0;
const TOOLTIP_GAP: i32 = 6;
/// Long enough to notice the bar when a session fills the screen.
const FIRST_LINGER_MS: u32 = 3000;

#[derive(Clone, Copy)]
struct Press {
    item: Item,
    /// Where it started, in the parent.
    start: (i32, i32),
    /// How far from the start of the bar it is held.
    grip: i32,
    dragging: bool,
}

// The layered window covers both surfaces. Transparent pixels between them
// pass through to the desktop. Keep the anchor in physical pixels at any DPI.
struct Layout {
    origin: (i32, i32),
    size: (i32, i32),
    strip: Area,
    icon: Option<Area>,
}

fn arrange(
    place: Place,
    screen: (i32, i32),
    size: (i32, i32),
    dpi: u32,
    popup: bool,
    progress: f32,
) -> Layout {
    let margin = scale(MARGIN, dpi);
    let unit = 96. / dpi as f32;
    let (w, h) = size;
    let (mut x, mut y) = place.position(size, screen, margin);
    if !popup {
        return Layout {
            origin: (x, y),
            size,
            strip: Area::new(0., 0., w as f32 * unit, h as f32 * unit),
            icon: None,
        };
    }
    let side = scale(THICKNESS as i32, dpi);
    let (ax, ay) = place.position((side, side), screen, margin);
    let gap = scale(6, dpi);
    let shift = ((1. - progress) * gap as f32).round() as i32;
    let (mut dx, mut dy) = (0, 0);
    if !place.edge.is_vertical() {
        x = (ax + (side - w) / 2).clamp(margin, (screen.0 - margin - w).max(margin));
    }
    if ay >= h + gap + margin {
        y = ay - gap - h;
        dy = shift;
    } else if place.edge.is_vertical() {
        y = (ay + (side - h) / 2).clamp(margin, (screen.1 - margin - h).max(margin));
        if place.edge == Edge::Right {
            x = ax - gap - w;
            dx = shift;
        } else {
            x = ax + side + gap;
            dx = -shift;
        }
    } else {
        y = ay + side + gap;
        dy = -shift;
    }
    let (left, top) = (ax.min(x), ay.min(y));
    let rect = |x: i32, y: i32, w: i32, h: i32| {
        Area::new(
            (x - left) as f32 * unit,
            (y - top) as f32 * unit,
            w as f32 * unit,
            h as f32 * unit,
        )
    };
    Layout {
        origin: (left, top),
        size: ((ax + side).max(x + w) - left, (ay + side).max(y + h) - top),
        strip: rect(x + dx, y + dy, w, h),
        icon: Some(rect(ax, ay, side, side)),
    }
}

fn tooltip_text(item: Item, place: Place, open: bool, smart_sizing: bool) -> Option<&'static str> {
    match item {
        Item::Logo => Some(if place.small && !open {
            "Expand toolbar (drag to move)"
        } else {
            "Collapse toolbar (drag to move)"
        }),
        Item::Title => None,
        Item::Network | Item::Rates => Some(if place.network {
            "Hide connection stats"
        } else {
            "Show connection stats"
        }),
        Item::Pin => Some(if place.pinned {
            "Unpin toolbar"
        } else {
            "Pin toolbar"
        }),
        Item::Command(Command::SendCtrlAltDel) => Some("Send Ctrl+Alt+Del (Ctrl+Alt+End)"),
        Item::Command(Command::TypeClipboard) => Some("Type clipboard as keystrokes"),
        Item::Command(Command::Screenshot) => Some("Copy & save screenshot"),
        Item::Command(Command::ToggleSmartSizing) => Some(if smart_sizing {
            "Smart sizing: on"
        } else {
            "Smart sizing: off"
        }),
        Item::Command(Command::Reconnect) => Some("Reconnect"),
        Item::Command(Command::Minimize) => Some("Minimize"),
        Item::Command(Command::Window) => Some("Exit full screen (Ctrl+Alt+Break)"),
        Item::Command(Command::FullScreen) => Some("Full screen (Ctrl+Alt+Break)"),
        Item::Command(Command::Close) => Some("Disconnect"),
    }
}

fn place_tooltip(
    edge: Edge,
    anchor_origin: (i32, i32),
    anchor_size: (i32, i32),
    item_rect: RECT,
    tip_size: (i32, i32),
    gap: i32,
    margin: i32,
) -> (i32, i32) {
    let min_x = anchor_origin.0 + margin;
    let max_x = (anchor_origin.0 + anchor_size.0 - margin - tip_size.0).max(min_x);
    let min_y = anchor_origin.1 + margin;
    let max_y = (anchor_origin.1 + anchor_size.1 - margin - tip_size.1).max(min_y);
    let center_x = (item_rect.left + item_rect.right - tip_size.0) / 2;
    let center_y = (item_rect.top + item_rect.bottom - tip_size.1) / 2;
    let (x, y) = match edge {
        Edge::Top => (center_x, item_rect.bottom + gap),
        Edge::Bottom => (center_x, item_rect.top - gap - tip_size.1),
        Edge::Left => (item_rect.right + gap, center_y),
        Edge::Right => (item_rect.left - gap - tip_size.0, center_y),
    };
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

pub struct Bar {
    window: HWND,
    tip_window: HWND,
    parent: HWND,
    /// Sent to the parent with a [`Command`] when a button is clicked.
    message: u32,
    painter: Rc<Painter>,
    title: String,
    title_width: f32,
    file: PathBuf,
    place: Cell<Place>,
    network: Cell<crate::network::Sample>,
    smart_sizing: Cell<bool>,
    /// Sub-rectangle of the parent client area to anchor the bar to (e.g. primary monitor in multimon).
    anchor_rect: Cell<Option<RECT>>,
    flash: RefCell<Option<(Instant, String)>>,
    /// The session fills the screen.
    active: Cell<bool>,
    visible: Cell<bool>,
    reveal: Cell<Option<Instant>>,
    highlight: Cell<Option<Instant>>,
    /// The small button shows the whole bar for a moment.
    open: Cell<bool>,
    hovered: Cell<Option<Item>>,
    tip_visible: Cell<bool>,
    hit_areas: RefCell<Vec<(Item, Area)>>,
    pressed: Cell<Option<Press>>,
    tracking: Cell<bool>,
}

impl Bar {
    /// `pinned` counts until the user pins or unpins a bar for the first time.
    pub fn new(
        parent: HWND,
        message: u32,
        painter: Rc<Painter>,
        title: &str,
        pinned: bool,
    ) -> windows::core::Result<Box<Self>> {
        // SAFETY: loads a system cursor.
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW)? };
        let window = create_window(Class {
            name: w!("rdp-rust.bar"),
            procedure,
            icon: Default::default(),
            cursor,
            background: HBRUSH::default(),
            title: "",
            style: WS_CHILD | WS_CLIPSIBLINGS,
            ex_style: WS_EX_LAYERED,
            parent: Some(parent),
        })?;
        let tip_window = create_window(Class {
            name: w!("rdp-rust.bar.tip"),
            procedure: tip_procedure,
            icon: Default::default(),
            cursor,
            background: HBRUSH::default(),
            title: "",
            style: WS_CHILD | WS_CLIPSIBLINGS,
            ex_style: WS_EX_LAYERED | WS_EX_TRANSPARENT,
            parent: Some(parent),
        })?;
        let file = crate::win::data_directory().join("connection_bar");
        let bar = Box::new(Self {
            window,
            tip_window,
            parent,
            message,
            title_width: painter
                .measure(title, TITLE_SIZE, f32::MAX, Align::Line)
                .0
                .min(MAX_TITLE),
            painter,
            title: title.to_owned(),
            network: Cell::default(),
            smart_sizing: Cell::new(false),
            anchor_rect: Cell::new(None),
            flash: RefCell::default(),
            place: Cell::new(Place::load(&file, pinned)),
            file,
            active: Cell::new(false),
            visible: Cell::new(false),
            reveal: Cell::default(),
            highlight: Cell::default(),
            open: Cell::new(false),
            hovered: Cell::new(None),
            tip_visible: Cell::new(false),
            hit_areas: RefCell::default(),
            pressed: Cell::new(None),
            tracking: Cell::new(false),
        });
        attach(window, &*bar);
        Ok(bar)
    }

    /// The session fills the screen now.
    pub fn enter(&self) {
        self.active.set(true);
        // Another session may have moved it.
        self.place
            .set(Place::load(&self.file, self.place.get().pinned));
        let place = self.place.get();
        self.open.set(place.small && place.pinned);
        self.show();
        self.hide_after(FIRST_LINGER_MS);
    }

    pub fn leave(&self) {
        self.active.set(false);
        self.open.set(false);
        self.hide();
    }

    /// Brings a hidden bar back when the pointer is pushed against its side.
    pub fn on_pointer(&self, point: (i32, i32)) {
        let (offset, size) = self.anchor_area();
        let rel = (point.0 - offset.0, point.1 - offset.1);
        if self.active.get()
            && !self.visible.get()
            && (0..size.0).contains(&rel.0)
            && (0..size.1).contains(&rel.1)
            && self.place.get().edge.touches(rel, size)
        {
            self.show();
            self.hide_after(LINGER_MS);
        }
    }

    pub fn set_smart_sizing(&self, enabled: bool) {
        if self.smart_sizing.replace(enabled) != enabled && self.visible.get() {
            self.update();
        }
    }

    pub fn set_anchor_rect(&self, rect: Option<RECT>) {
        self.anchor_rect.set(rect);
        if self.visible.get() {
            self.update();
        }
    }

    pub fn flash_message(&self, message: &str) {
        self.flash
            .replace(Some((Instant::now(), message.to_owned())));
        if self.active.get() {
            self.show();
            self.hide_after(2000);
        }
    }

    /// Call when the size of the screen changed.
    pub fn layout(&self) {
        if self.visible.get() {
            self.show();
        }
    }

    fn show(&self) {
        if !self.visible.replace(true) {
            self.animate(&self.reveal);
        }
        self.update();
    }

    fn animate(&self, start: &Cell<Option<Instant>>) {
        start.set(None);
        if motion::enabled() {
            // SAFETY: window-owned timer, no callback or retained pointer.
            if unsafe { SetTimer(Some(self.window), TIMER_MOTION, 16, None) } != 0 {
                start.set(Some(Instant::now()));
            }
        }
    }

    fn tick(&self) {
        if !self.visible.get()
            || (motion::progress(self.reveal.get(), 170) >= 1.
                && motion::progress(self.highlight.get(), 110) >= 1.)
        {
            // SAFETY: this timer belongs to the bar.
            let _ = unsafe { KillTimer(Some(self.window), TIMER_MOTION) };
            self.reveal.set(None);
            self.highlight.set(None);
        }
        self.update();
    }

    fn hide(&self) {
        self.hovered.set(None);
        self.hide_tooltip();
        if self.visible.replace(false) {
            // SAFETY: the window lives as long as `self`.
            let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        }
    }

    fn hide_tooltip(&self) {
        // SAFETY: stopping an inactive timer is harmless.
        let _ = unsafe { KillTimer(Some(self.window), TIMER_TOOLTIP) };
        if self.tip_visible.replace(false) {
            // SAFETY: the tooltip window lives as long as `self`.
            let _ = unsafe { ShowWindow(self.tip_window, SW_HIDE) };
        }
    }

    fn show_tooltip(&self) {
        // SAFETY: stop the one-shot hover timer.
        let _ = unsafe { KillTimer(Some(self.window), TIMER_TOOLTIP) };
        if !self.visible.get() || self.pressed.get().is_some() {
            return self.hide_tooltip();
        }
        let Some(item) = self.hovered.get() else {
            return self.hide_tooltip();
        };
        let place = self.place.get();
        let Some(text) = tooltip_text(item, place, self.open.get(), self.smart_sizing.get()) else {
            return self.hide_tooltip();
        };
        let Some(item_area) = self
            .hit_areas
            .borrow()
            .iter()
            .find(|(candidate, _)| *candidate == item)
            .map(|(_, area)| *area)
        else {
            return self.hide_tooltip();
        };
        let dpi = self.dpi();
        let k = dpi as f32 / 96.0;
        let (text_w, _) = self
            .painter
            .measure(text, TOOLTIP_TEXT_SIZE, f32::MAX, Align::Line);
        let logical_w = text_w + 2.0 * TOOLTIP_PAD_X;
        let logical_h = TOOLTIP_HEIGHT;
        let tip_size = ((logical_w * k).ceil() as i32, (logical_h * k).ceil() as i32);
        let (left_px, top_px) = self.in_parent(
            (item_area.left * k).round() as i32,
            (item_area.top * k).round() as i32,
        );
        let item_rect = RECT {
            left: left_px,
            top: top_px,
            right: left_px + (item_area.width * k).round() as i32,
            bottom: top_px + (item_area.height * k).round() as i32,
        };
        let (anchor_origin, anchor_size) = self.anchor_area();
        let (x, y) = place_tooltip(
            place.edge,
            anchor_origin,
            anchor_size,
            item_rect,
            tip_size,
            scale(TOOLTIP_GAP, dpi),
            scale(MARGIN, dpi),
        );
        let theme = Theme::current();
        let picture = self.painter.draw(tip_size, dpi, |graphics| {
            let box_area = Area::new(0.0, 0.0, logical_w, logical_h);
            graphics.fill(box_area, TOOLTIP_RADIUS, theme.background);
            graphics.outline(box_area, TOOLTIP_RADIUS, theme.border);
            graphics.text(
                text,
                box_area,
                TOOLTIP_TEXT_SIZE,
                theme.foreground,
                Align::Center,
            );
        });
        if let Ok(picture) = picture {
            // SAFETY: the tooltip window lives as long as `self`.
            unsafe {
                let _ = SetWindowPos(
                    self.tip_window,
                    Some(HWND_TOP),
                    x,
                    y,
                    tip_size.0,
                    tip_size.1,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            picture.show_in(self.tip_window, u8::MAX);
            self.tip_visible.set(true);
        }
    }

    fn hide_after(&self, milliseconds: u32) {
        // SAFETY: the window lives as long as `self`.
        unsafe { SetTimer(Some(self.window), TIMER_HIDE, milliseconds, None) };
    }

    fn on_timer(&self) {
        // SAFETY: the window lives as long as `self`.
        let _ = unsafe { KillTimer(Some(self.window), TIMER_HIDE) };
        if self.tracking.get() || self.pressed.get().is_some() {
            return;
        }
        let place = self.place.get();
        if place.pinned {
            return;
        }
        if place.small {
            self.open.set(false);
            self.update();
        } else {
            self.hide();
        }
    }

    pub fn set_network(&self, sample: crate::network::Sample) {
        let place = self.place.get();
        if self.network.replace(sample) != sample
            && self.visible.get()
            && place.network
            && (!place.small || self.open.get())
        {
            self.update();
        }
    }

    fn dpi(&self) -> u32 {
        // SAFETY: plain query.
        unsafe { GetDpiForWindow(self.window) }
    }

    /// The `(origin, size)` of the region the bar anchors inside (full client area, or primary
    /// monitor sub-rect in multi-monitor full screen).
    fn anchor_area(&self) -> ((i32, i32), (i32, i32)) {
        if let Some(rect) = self.anchor_rect.get() {
            let w = (rect.right - rect.left).max(1);
            let h = (rect.bottom - rect.top).max(1);
            return ((rect.left, rect.top), (w, h));
        }
        let mut area = RECT::default();
        // SAFETY: plain query.
        let _ = unsafe { GetClientRect(self.parent, &mut area) };
        ((0, 0), (area.right, area.bottom))
    }

    fn area(&self) -> (i32, i32) {
        self.anchor_area().1
    }

    /// The size and the parts of the bar when it is at `edge`.
    fn parts(&self, edge: Edge) -> ((f32, f32), Vec<(Item, Area)>) {
        let small = self.place.get().small;
        if small && !self.open.get() {
            return (
                (THICKNESS, THICKNESS),
                vec![(Item::Logo, Area::new(0.0, 0.0, THICKNESS, THICKNESS))],
            );
        }
        let mut items = Vec::new();
        if !small {
            items.push((Item::Logo, BUTTON));
        }
        let vertical = edge.is_vertical();
        let available = if vertical {
            self.area().1
        } else {
            self.area().0
        };
        let available = (available - 2 * MARGIN) as f32 * 96.0 / self.dpi() as f32;
        let controls = BUTTON * (items.len() + 1 + ACTIONS.len()) as f32 + 2.0 * PADDING;
        let space = (available - controls).max(0.0);
        let meter = if vertical { 156.0 } else { 248.0 };
        let show_rates = self.place.get().network && space >= meter;
        let room = space - if show_rates { meter } else { 0.0 };
        if !vertical && room >= 40.0 {
            items.push((Item::Title, (self.title_width + 12.0).min(room)));
        }
        items.push((Item::Network, BUTTON));
        if show_rates {
            items.push((Item::Rates, meter));
        }
        for item in ACTIONS {
            items.push((item, BUTTON));
        }
        let mut start = PADDING;
        let parts = items
            .into_iter()
            .map(|(item, length)| {
                let area = match edge.is_vertical() {
                    true => Area::new(PADDING, start, BUTTON, length),
                    false => Area::new(start, PADDING, length, BUTTON),
                };
                start += length;
                (item, area)
            })
            .collect();
        let length = start + PADDING;
        (
            if edge.is_vertical() {
                (THICKNESS, length)
            } else {
                (length, THICKNESS)
            },
            parts,
        )
    }

    fn size_at(&self, edge: Edge) -> (i32, i32) {
        let ((width, height), dpi) = (self.parts(edge).0, self.dpi());
        (
            scale(width.ceil() as i32, dpi),
            scale(height.ceil() as i32, dpi),
        )
    }

    fn surfaces(&self) -> (Layout, Vec<(Item, Area)>) {
        let place = self.place.get();
        let mut parts = self.parts(place.edge).1;
        let (anchor_origin, anchor_size) = self.anchor_area();
        let mut layout = arrange(
            place,
            anchor_size,
            self.size_at(place.edge),
            self.dpi(),
            place.small && self.open.get(),
            motion::progress(self.reveal.get(), 170),
        );
        layout.origin.0 += anchor_origin.0;
        layout.origin.1 += anchor_origin.1;
        if let Some(icon) = layout.icon {
            for (_, area) in &mut parts {
                // Keep Close at the far end when the popup grows upward.
                if place.edge.is_vertical()
                    && layout.strip.top < icon.top
                    && layout.strip.left == icon.left
                {
                    area.top = layout.strip.height - area.top - area.height;
                }
                area.left += layout.strip.left;
                area.top += layout.strip.top;
            }
            parts.push((Item::Logo, icon));
        }
        (layout, parts)
    }

    fn item_at(&self, x: i32, y: i32) -> Option<Item> {
        let unit = 96.0 / self.dpi() as f32;
        // Hit test the last painted frame, even between timer ticks.
        self.hit_areas
            .borrow()
            .iter()
            .copied()
            .find(|(_, area)| area.contains(x as f32 * unit, y as f32 * unit))
            .map(|(item, _)| item)
    }

    /// Moves the window to its place and draws it.
    fn update(&self) {
        if !self.visible.get() {
            return;
        }
        let (place, dpi, theme) = (self.place.get(), self.dpi(), Theme::current());
        let (layout, parts) = self.surfaces();
        let (left, top) = layout.origin;
        let size = layout.size;
        let highlight = motion::progress(self.highlight.get(), 110);
        let picture = self.painter.draw(size, dpi, |graphics| {
            for surface in [Some(layout.strip), layout.icon].into_iter().flatten() {
                graphics.fill(surface, RADIUS, theme.background);
                graphics.outline(surface, RADIUS, theme.border);
            }
            for &(item, area) in &parts {
                let hovered = self.hovered.get() == Some(item) && !item.is_handle();
                let color = match (item, hovered) {
                    (Item::Command(Command::Close), true) => {
                        graphics.fill(area.inset(3. * (1. - highlight)), 6.0, DANGER);
                        WHITE
                    }
                    (_, true) => {
                        graphics.fill(area.inset(3. * (1. - highlight)), 6.0, theme.hover);
                        theme.foreground
                    }
                    (Item::Pin, _) if place.pinned => theme.foreground,
                    (Item::Command(Command::ToggleSmartSizing), _) if self.smart_sizing.get() => {
                        theme.foreground
                    }
                    _ => theme.muted,
                };
                let glyph = match item {
                    Item::Logo => {
                        let logo = 20.0;
                        graphics.logo(
                            area.left + (area.width - logo) / 2.0,
                            area.top + (area.height - logo) / 2.0,
                            logo,
                        );
                        continue;
                    }
                    Item::Title => {
                        let text = Area {
                            left: area.left + 4.0,
                            width: area.width - 8.0,
                            ..area
                        };
                        let flash = self.flash.borrow().as_ref().and_then(|(when, msg)| {
                            (when.elapsed().as_secs() < 2).then(|| msg.clone())
                        });
                        let label = flash.as_deref().unwrap_or(&self.title);
                        graphics.text(label, text, TITLE_SIZE, theme.foreground, Align::Line);
                        continue;
                    }
                    Item::Network => {
                        let ink = if place.network {
                            theme.foreground
                        } else {
                            color
                        };
                        for i in 0..4 {
                            let height = 4.0 + 3.0 * i as f32;
                            graphics.fill(
                                Area::new(
                                    area.left + 9.0 + i as f32 * 4.0,
                                    area.top + 23.0 - height,
                                    2.0,
                                    height,
                                ),
                                0.8,
                                ink,
                            );
                        }
                        continue;
                    }
                    Item::Rates => {
                        let sample = self.network.get();
                        let (down, down_unit) = crate::network::rate(sample.down);
                        let (up, up_unit) = crate::network::rate(sample.up);
                        let values = [
                            ("↓", down, down_unit),
                            ("↑", up, up_unit),
                            (sample.source, sample.latency(), "ms"),
                        ];
                        for (i, (label, value, unit)) in values.iter().enumerate() {
                            if place.edge.is_vertical() {
                                for (j, text) in
                                    [*label, value.as_str(), *unit].into_iter().enumerate()
                                {
                                    let line = Area::new(
                                        area.left,
                                        area.top + i as f32 * 52.0 + j as f32 * 15.0,
                                        area.width,
                                        15.0,
                                    );
                                    graphics.text(
                                        text,
                                        line,
                                        11.0,
                                        if j == 1 { theme.foreground } else { color },
                                        Align::Center,
                                    );
                                }
                            } else {
                                let slot = area.width / 3.0;
                                let line = Area::new(
                                    area.left + i as f32 * slot,
                                    area.top,
                                    slot,
                                    area.height,
                                );
                                graphics.text(
                                    &format!("{label} {value} {unit}"),
                                    line,
                                    12.0,
                                    theme.foreground,
                                    Align::Center,
                                );
                            }
                        }
                        continue;
                    }
                    Item::Pin if place.pinned => Glyph::Unpin,
                    Item::Pin => Glyph::Pin,
                    Item::Command(Command::SendCtrlAltDel) => Glyph::Keyboard,
                    Item::Command(Command::TypeClipboard) => Glyph::Paste,
                    Item::Command(Command::Screenshot) => Glyph::Camera,
                    Item::Command(Command::ToggleSmartSizing) => Glyph::SmartSizing,
                    Item::Command(Command::Reconnect) => Glyph::Refresh,
                    Item::Command(Command::Minimize) => Glyph::Minimize,
                    Item::Command(Command::Window) => Glyph::Restore,
                    Item::Command(Command::FullScreen) => Glyph::FullScreen,
                    Item::Command(Command::Close) => Glyph::Close,
                };
                let size = if matches!(item, Item::Command(_)) {
                    crate::titlebar::GLYPH_SIZE
                } else {
                    12.0
                };
                graphics.glyph(glyph, area, size, color);
            }
        });
        let faint =
            place.small && !self.open.get() && !self.tracking.get() && self.pressed.get().is_none();
        // SAFETY: the window lives as long as `self`.
        unsafe {
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let _ = SetWindowPos(
                self.window,
                Some(HWND_TOP),
                left,
                top,
                size.0,
                size.1,
                flags,
            );
        }
        match picture {
            Ok(picture) => {
                self.hit_areas.replace(parts);
                let alpha = if faint { FAINT } else { u8::MAX };
                let opacity = if layout.icon.is_some() {
                    1.
                } else {
                    0.4 + 0.6 * motion::progress(self.reveal.get(), 170)
                };
                picture.show_in(self.window, (alpha as f32 * opacity).round() as u8);
            }
            Err(error) => tracing::warn!(%error, "Unable to draw the connection bar"),
        }
    }

    fn in_parent(&self, x: i32, y: i32) -> (i32, i32) {
        let mut point = [POINT { x, y }];
        // SAFETY: both windows exist.
        unsafe { MapWindowPoints(Some(self.window), Some(self.parent), &mut point) };
        (point[0].x, point[0].y)
    }

    fn on_mouse_move(&self, x: i32, y: i32) {
        if !self.tracking.replace(true) {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.window,
                ..Default::default()
            };
            // SAFETY: `track` is valid, and the window lives as long as `self`.
            let _ = unsafe { TrackMouseEvent(&mut track) };
            self.update();
        }
        let Some(mut press) = self.pressed.get() else {
            return self.hover(self.item_at(x, y));
        };
        let point = self.in_parent(x, y);
        let moved = (point.0 - press.start.0)
            .abs()
            .max((point.1 - press.start.1).abs());
        if !press.item.is_handle() || (!press.dragging && moved < scale(DRAG_START, self.dpi())) {
            return;
        }
        if !press.dragging && press.item == Item::Logo && self.open.replace(false) {
            let place = self.place.get();
            let origin = place.position(
                self.size_at(place.edge),
                self.area(),
                scale(MARGIN, self.dpi()),
            );
            press.grip = if place.edge.is_vertical() {
                press.start.1 - origin.1
            } else {
                press.start.0 - origin.0
            };
            self.update();
        }
        press.dragging = true;
        self.pressed.set(Some(press));
        let mut place = self.place.get();
        let (margin, snap) = (scale(MARGIN, self.dpi()), scale(SNAP, self.dpi()));
        let (anchor_origin, anchor_size) = self.anchor_area();
        let rel_point = (point.0 - anchor_origin.0, point.1 - anchor_origin.1);
        place.drag(
            rel_point,
            anchor_size,
            |edge| self.size_at(edge),
            press.grip,
            margin,
            snap,
        );
        if self.place.replace(place) != place {
            self.update();
        }
    }

    fn hover(&self, item: Option<Item>) {
        if self.hovered.replace(item) != item {
            if item.is_some_and(|i| !i.is_handle()) {
                self.animate(&self.highlight);
            }
            self.update();
            match item {
                Some(item)
                    if tooltip_text(
                        item,
                        self.place.get(),
                        self.open.get(),
                        self.smart_sizing.get(),
                    )
                    .is_some() =>
                {
                    if self.tip_visible.get() {
                        self.show_tooltip();
                    } else {
                        // SAFETY: window-owned timer.
                        unsafe {
                            SetTimer(Some(self.window), TIMER_TOOLTIP, TOOLTIP_DELAY_MS, None);
                        }
                    }
                }
                _ => self.hide_tooltip(),
            }
        }
    }

    fn on_press(&self, x: i32, y: i32) {
        self.hide_tooltip();
        let Some(item) = self.item_at(x, y) else {
            return;
        };
        let grip = if self.place.get().edge.is_vertical() {
            y
        } else {
            x
        };
        self.pressed.set(Some(Press {
            item,
            start: self.in_parent(x, y),
            grip,
            dragging: false,
        }));
        // SAFETY: the window lives as long as `self`.
        unsafe { SetCapture(self.window) };
    }

    fn on_release(&self, x: i32, y: i32) {
        let Some(press) = self.pressed.take() else {
            return;
        };
        // SAFETY: plain calls; only this window's own capture is released.
        unsafe {
            if GetCapture() == self.window {
                let _ = ReleaseCapture();
            }
        }
        let mut place = self.place.get();
        if !press.dragging {
            if self.item_at(x, y) != Some(press.item) {
                return;
            }
            match press.item {
                Item::Logo => {
                    // Explicitly collapsing the toolbar also releases its pin.
                    let expand = place.small && !self.open.get();
                    place.small = true;
                    place.pinned = false;
                    self.open.set(expand);
                    if self.open.get() {
                        self.animate(&self.reveal);
                    } else {
                        self.reveal.set(None);
                    }
                }
                Item::Title => return,
                Item::Network | Item::Rates => place.network = !place.network,
                Item::Pin => place.pinned = !place.pinned,
                Item::Command(command) => {
                    self.open.set(place.small && place.pinned);
                    self.hovered.set(None);
                    // SAFETY: the parent outlives its child.
                    unsafe {
                        SendMessageW(
                            self.parent,
                            self.message,
                            Some(WPARAM(command as usize)),
                            None,
                        )
                    };
                    return;
                }
            }
        }
        if place.small && place.pinned {
            self.open.set(true);
        }
        self.place.set(place);
        self.hovered.set(None);
        self.update();
        // What was moved or shrunk may no longer be under the pointer.
        self.hide_after(LINGER_MS);
        if let Err(error) = place.save(&self.file) {
            tracing::warn!(%error, "Unable to remember where the connection bar is");
        }
    }

    fn on_leave(&self) {
        self.tracking.set(false);
        self.hovered.set(None);
        self.hide_tooltip();
        self.update();
        self.hide_after(LINGER_MS);
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        detach(self.window);
        // SAFETY: the windows belong to this thread. They may be gone with their parent.
        let _ = unsafe { DestroyWindow(self.tip_window) };
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

extern "system" fn tip_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    // SAFETY: forwards unhandled messages to Windows.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: only `Bar::new` attaches state to this class, and `drop` detaches it.
    let bar = unsafe { attached::<Bar>(window) };
    let (x, y) = (
        i32::from(lparam.0 as i16),
        i32::from((lparam.0 >> 16) as i16),
    );
    match (message, bar) {
        (WM_MOUSEMOVE, Some(bar)) => bar.on_mouse_move(x, y),
        (WM_MOUSELEAVE, Some(bar)) => bar.on_leave(),
        (WM_LBUTTONDOWN, Some(bar)) => bar.on_press(x, y),
        (WM_LBUTTONUP, Some(bar)) => bar.on_release(x, y),
        // Something else took the mouse in the middle of a drag.
        (WM_CAPTURECHANGED, Some(bar)) => bar.pressed.set(None),
        (WM_TIMER, Some(bar)) if wparam.0 == TIMER_MOTION => bar.tick(),
        (WM_TIMER, Some(bar)) if wparam.0 == TIMER_HIDE => bar.on_timer(),
        (WM_TIMER, Some(bar)) if wparam.0 == TIMER_TOOLTIP => bar.show_tooltip(),
        // The session keeps the keyboard.
        (WM_MOUSEACTIVATE, _) => return LRESULT(MA_NOACTIVATE as isize),
        // SAFETY: the arguments are the ones this procedure got.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn popup_keeps_anchor_under_pointer() {
        let screen = (1920, 1080);
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            for along in [0., 0.3, 0.5, 0.90625, 1.] {
                let place = Place {
                    edge,
                    along,
                    small: true,
                    ..Default::default()
                };
                for dpi in [96, 120, 144, 192] {
                    let side = scale(40, dpi);
                    let length = scale(324, dpi);
                    let anchor = place.position((side, side), screen, scale(MARGIN, dpi));
                    let size = if edge.is_vertical() {
                        (side, length)
                    } else {
                        (length, side)
                    };
                    for t in [0., 0.5, 1.] {
                        let l = arrange(place, screen, size, dpi, true, t);
                        let icon = l.icon.unwrap();
                        let k = dpi as f32 / 96.;
                        assert_eq!(
                            (
                                l.origin.0 + (icon.left * k).round() as i32,
                                l.origin.1 + (icon.top * k).round() as i32
                            ),
                            anchor
                        );
                        assert!(
                            l.origin.0 >= 0
                                && l.origin.1 >= 0
                                && l.origin.0 + l.size.0 <= screen.0
                                && l.origin.1 + l.size.1 <= screen.1
                        );
                        let a = l.strip;
                        assert!(
                            a.top + a.height <= icon.top + 0.01
                                || icon.top + icon.height <= a.top + 0.01
                                || a.left + a.width <= icon.left + 0.01
                                || icon.left + icon.width <= a.left + 0.01
                        );
                        if along == 0.90625 && edge == Edge::Right {
                            assert!(a.top + a.height <= icon.top + 0.01);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn tooltips_cover_actions_and_stay_within_bounds() {
        let place = Place::default();
        for item in ACTIONS {
            assert!(tooltip_text(item, place, false, false).is_some());
        }
        assert!(tooltip_text(Item::Network, place, false, false).is_some());
        assert!(tooltip_text(Item::Logo, place, false, false).is_some());
        assert!(tooltip_text(Item::Title, place, false, false).is_none());

        let anchor = (0, 0);
        let screen = (1920, 1080);
        let tip = (180, 28);
        let (x, y) = place_tooltip(
            Edge::Top,
            anchor,
            screen,
            RECT {
                left: 1880,
                top: 8,
                right: 1912,
                bottom: 40,
            },
            tip,
            6,
            8,
        );
        assert!(x >= 8 && x + tip.0 <= screen.0 - 8);
        assert_eq!(y, 46);
    }
}
