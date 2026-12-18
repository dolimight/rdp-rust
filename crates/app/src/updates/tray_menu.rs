//! Custom Direct2D popup menu for the system tray icon, matching RDP Rust's pure-black/light theme
//! and offering 2-click quick launch for pinned and recent saved computers.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HBRUSH, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, HWND_TOPMOST, IDC_ARROW, LoadCursorW, PostMessageW, SW_HIDE,
    SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindow, WA_INACTIVE, WM_ACTIVATE,
    WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_POPUP,
};
use windows::core::w;

use crate::paint::{Align, Area, DANGER, Glyph, Painter, Theme, WHITE};
use crate::win::{Class, attach, attached, create_window, detach, scale};

const MENU_WIDTH: f32 = 286.0;
const OUTER_PAD: f32 = 6.0;
const HEADER_HEIGHT: f32 = 38.0;
const SECTION_HEIGHT: f32 = 22.0;
const ITEM_HEIGHT: f32 = 34.0;
const COMPUTER_HEIGHT: f32 = 38.0;
const DIVIDER_HEIGHT: f32 = 9.0;
const RADIUS: f32 = 10.0;
const ITEM_RADIUS: f32 = 6.0;
const SCREEN_MARGIN: i32 = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAction {
    OpenLauncher,
    OpenUpdates,
    CheckUpdates,
    Quit,
    ConnectProfile(String),
}

#[derive(Clone)]
pub enum MenuRow {
    Header {
        title: String,
        badge: String,
    },
    Section(String),
    Divider,
    Item {
        glyph: Glyph,
        accent_glyph: bool,
        label: String,
        subtitle: Option<String>,
        danger: bool,
        action: MenuAction,
    },
}

impl MenuRow {
    fn height(&self) -> f32 {
        match self {
            Self::Header { .. } => HEADER_HEIGHT,
            Self::Section(_) => SECTION_HEIGHT,
            Self::Divider => DIVIDER_HEIGHT,
            Self::Item { subtitle, .. } => {
                if subtitle.is_some() {
                    COMPUTER_HEIGHT
                } else {
                    ITEM_HEIGHT
                }
            }
        }
    }

    fn is_interactive(&self) -> bool {
        matches!(self, Self::Item { .. })
    }
}

pub struct TrayMenu {
    window: HWND,
    owner: HWND,
    command_msg: u32,
    painter: Painter,
    rows: RefCell<Vec<MenuRow>>,
    hit_areas: RefCell<Vec<(usize, Area)>>,
    hovered: Cell<Option<usize>>,
    visible: Cell<bool>,
    last_hidden: Cell<Option<Instant>>,
    tracking: Cell<bool>,
    pending_action: RefCell<Option<MenuAction>>,
}

impl TrayMenu {
    pub fn new(owner: HWND, command_msg: u32) -> windows::core::Result<Box<Self>> {
        let painter = Painter::new()?;
        // SAFETY: loads a standard system cursor.
        let cursor = unsafe { LoadCursorW(None, IDC_ARROW)? };
        let window = create_window(Class {
            name: if crate::win::IS_DEV {
                w!("RDPRustDevTrayMenu")
            } else {
                w!("RDPRustTrayMenu")
            },
            procedure,
            icon: Default::default(),
            cursor,
            background: HBRUSH::default(),
            title: "",
            style: WS_POPUP,
            ex_style: WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            parent: None,
        })?;
        let menu = Box::new(Self {
            window,
            owner,
            command_msg,
            painter,
            rows: RefCell::new(Vec::new()),
            hit_areas: RefCell::new(Vec::new()),
            hovered: Cell::new(None),
            visible: Cell::new(false),
            last_hidden: Cell::new(None),
            tracking: Cell::new(false),
            pending_action: RefCell::new(None),
        });
        attach(window, &*menu);
        Ok(menu)
    }

    pub fn take_action(&self) -> Option<MenuAction> {
        self.pending_action.borrow_mut().take()
    }

    pub fn is_visible(&self) -> bool {
        self.visible.get()
    }

    pub fn was_just_hidden(&self, within: Duration) -> bool {
        self.last_hidden
            .get()
            .is_some_and(|at| at.elapsed() < within)
    }

    pub fn hide(&self) {
        self.hovered.set(None);
        self.tracking.set(false);
        if self.visible.replace(false) {
            self.last_hidden.set(Some(Instant::now()));
            // SAFETY: window lives as long as `self`.
            let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        }
    }

    pub fn show(&self, cursor: POINT, rows: Vec<MenuRow>) {
        *self.rows.borrow_mut() = rows;
        self.hovered.set(None);
        self.tracking.set(false);
        self.visible.set(true);

        let logical_height = self.total_height();
        let work = work_area_at(cursor);
        let dpi = self.dpi_for_work(cursor);
        let width_px = scale(MENU_WIDTH.ceil() as i32, dpi);
        let height_px = scale(logical_height.ceil() as i32, dpi);
        let (x, y) = place_popup(
            cursor,
            (width_px, height_px),
            work,
            scale(SCREEN_MARGIN, dpi),
        );

        // SAFETY: positions and activates our own popup window above the taskbar.
        unsafe {
            let _ = SetWindowPos(
                self.window,
                Some(HWND_TOPMOST),
                x,
                y,
                width_px,
                height_px,
                SWP_SHOWWINDOW,
            );
            let _ = SetForegroundWindow(self.window);
        }
        self.draw(dpi, (width_px, height_px));
    }

    fn dpi_for_work(&self, _cursor: POINT) -> u32 {
        // SAFETY: valid window owned by this thread.
        let dpi = unsafe { GetDpiForWindow(self.window) };
        if dpi == 0 { 96 } else { dpi }
    }

    fn total_height(&self) -> f32 {
        let rows = self.rows.borrow();
        OUTER_PAD * 2.0 + rows.iter().map(MenuRow::height).sum::<f32>()
    }

    fn redraw(&self) {
        if !self.visible.get() {
            return;
        }
        // SAFETY: valid window owned by this thread.
        let dpi = unsafe { GetDpiForWindow(self.window) }.max(96);
        let width_px = scale(MENU_WIDTH.ceil() as i32, dpi);
        let height_px = scale(self.total_height().ceil() as i32, dpi);
        self.draw(dpi, (width_px, height_px));
    }

    fn draw(&self, dpi: u32, size_px: (i32, i32)) {
        let theme = Theme::current();
        let rows = self.rows.borrow();
        let hovered = self.hovered.get();
        let mut hit_areas = Vec::new();
        let total_h = self.total_height();

        let picture = self.painter.draw(size_px, dpi, |graphics| {
            let panel = Area::new(0.0, 0.0, MENU_WIDTH, total_h);
            graphics.fill(panel, RADIUS, theme.background);
            graphics.outline(panel, RADIUS, theme.border);

            let mut y = OUTER_PAD;
            for (idx, row) in rows.iter().enumerate() {
                let h = row.height();
                match row {
                    MenuRow::Header { title, badge } => {
                        graphics.logo(OUTER_PAD + 8.0, y + (h - 18.0) / 2.0, 18.0);
                        let title_area =
                            Area::new(OUTER_PAD + 34.0, y, MENU_WIDTH - OUTER_PAD * 2.0 - 96.0, h);
                        graphics.text(title, title_area, 13.0, theme.foreground, Align::Line);

                        let (badge_w, _) = self.painter.measure(badge, 10.5, 90.0, Align::Line);
                        let pill_w = (badge_w + 12.0).min(86.0);
                        let pill_h = 18.0;
                        let pill = Area::new(
                            MENU_WIDTH - OUTER_PAD - 8.0 - pill_w,
                            y + (h - pill_h) / 2.0,
                            pill_w,
                            pill_h,
                        );
                        graphics.fill(pill, 4.0, theme.button);
                        graphics.outline(pill, 4.0, theme.border);
                        graphics.text(badge, pill, 10.5, theme.muted, Align::Center);
                    }
                    MenuRow::Section(label) => {
                        let area = Area::new(
                            OUTER_PAD + 10.0,
                            y + 2.0,
                            MENU_WIDTH - OUTER_PAD * 2.0 - 20.0,
                            h - 2.0,
                        );
                        graphics.text(label, area, 10.5, theme.muted, Align::Line);
                    }
                    MenuRow::Divider => {
                        let line = Area::new(
                            OUTER_PAD + 6.0,
                            y + (h - 1.0) / 2.0,
                            MENU_WIDTH - OUTER_PAD * 2.0 - 12.0,
                            1.0,
                        );
                        graphics.fill(line, 0.0, theme.border);
                    }
                    MenuRow::Item {
                        glyph,
                        accent_glyph,
                        label,
                        subtitle,
                        danger,
                        ..
                    } => {
                        let area = Area::new(OUTER_PAD, y, MENU_WIDTH - OUTER_PAD * 2.0, h);
                        hit_areas.push((idx, area));
                        let is_hovered = hovered == Some(idx);
                        if is_hovered {
                            let bg = if *danger { DANGER } else { theme.hover };
                            graphics.fill(area, ITEM_RADIUS, bg);
                        }
                        let glyph_color = if is_hovered && *danger {
                            WHITE
                        } else if *accent_glyph {
                            theme.accent
                        } else if is_hovered {
                            theme.foreground
                        } else {
                            theme.muted
                        };
                        let label_color = if is_hovered && *danger {
                            WHITE
                        } else {
                            theme.foreground
                        };
                        let sub_color = if is_hovered && *danger {
                            WHITE
                        } else {
                            theme.muted
                        };
                        let glyph_area = Area::new(area.left + 8.0, area.top, 22.0, area.height);
                        graphics.glyph(*glyph, glyph_area, 13.0, glyph_color);

                        let text_x = area.left + 36.0;
                        let text_w = area.width - 44.0;
                        if let Some(sub) = subtitle {
                            let title_area = Area::new(text_x, area.top + 3.0, text_w, 17.0);
                            let sub_area = Area::new(text_x, area.top + 19.0, text_w, 15.0);
                            graphics.text(label, title_area, 12.5, label_color, Align::Line);
                            graphics.text(sub, sub_area, 10.5, sub_color, Align::Line);
                        } else {
                            let label_area = Area::new(text_x, area.top, text_w, area.height);
                            graphics.text(label, label_area, 12.5, label_color, Align::Line);
                        }
                    }
                }
                y += h;
            }
        });

        drop(rows);
        self.hit_areas.replace(hit_areas);
        if let Ok(picture) = picture {
            picture.show_in(self.window, u8::MAX);
        }
    }

    fn item_at(&self, x_px: i32, y_px: i32) -> Option<usize> {
        // SAFETY: valid window owned by this thread.
        let dpi = unsafe { GetDpiForWindow(self.window) }.max(96);
        let unit = 96.0 / dpi as f32;
        let (x, y) = (x_px as f32 * unit, y_px as f32 * unit);
        self.hit_areas
            .borrow()
            .iter()
            .find(|(_, area)| area.contains(x, y))
            .map(|(idx, _)| *idx)
    }

    fn on_mouse_move(&self, x: i32, y: i32) {
        if !self.tracking.replace(true) {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.window,
                ..Default::default()
            };
            // SAFETY: valid window owned by this thread.
            let _ = unsafe { TrackMouseEvent(&mut track) };
        }
        let next = self.item_at(x, y);
        if self.hovered.replace(next) != next {
            self.redraw();
        }
    }

    fn on_mouse_leave(&self) {
        self.tracking.set(false);
        if self.hovered.take().is_some() {
            self.redraw();
        }
    }

    fn activate_index(&self, idx: usize) {
        let action = self.rows.borrow().get(idx).and_then(|row| match row {
            MenuRow::Item { action, .. } => Some(action.clone()),
            _ => None,
        });
        self.hide();
        if let Some(action) = action {
            *self.pending_action.borrow_mut() = Some(action);
            // SAFETY: notifies our own background agent window.
            unsafe {
                let _ = PostMessageW(Some(self.owner), self.command_msg, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn move_selection(&self, step: isize) {
        let interactive: Vec<usize> = self
            .rows
            .borrow()
            .iter()
            .enumerate()
            .filter_map(|(i, row)| row.is_interactive().then_some(i))
            .collect();
        if interactive.is_empty() {
            return;
        }
        let next = match self
            .hovered
            .get()
            .and_then(|h| interactive.iter().position(|&i| i == h))
        {
            Some(pos) => {
                let len = interactive.len() as isize;
                let idx = (pos as isize + step).rem_euclid(len) as usize;
                interactive[idx]
            }
            None => {
                if step >= 0 {
                    interactive[0]
                } else {
                    *interactive.last().unwrap()
                }
            }
        };
        if self.hovered.replace(Some(next)) != Some(next) {
            self.redraw();
        }
    }

    fn on_key_down(&self, vk: u16) {
        if vk == VK_ESCAPE.0 {
            self.hide();
        } else if vk == VK_DOWN.0 {
            self.move_selection(1);
        } else if vk == VK_UP.0 {
            self.move_selection(-1);
        } else if vk == VK_RETURN.0
            && let Some(idx) = self.hovered.get()
        {
            self.activate_index(idx);
        }
    }
}

impl Drop for TrayMenu {
    fn drop(&mut self) {
        // SAFETY: window belongs to this thread and is detached before destruction.
        unsafe {
            detach(self.window);
            let _ = DestroyWindow(self.window);
        }
    }
}

fn work_area_at(point: POINT) -> RECT {
    // SAFETY: standard monitor work-area query.
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info).as_bool() {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            }
        }
    }
}

fn place_popup(cursor: POINT, size: (i32, i32), work: RECT, margin: i32) -> (i32, i32) {
    let min_x = work.left + margin;
    let max_x = (work.right - margin - size.0).max(min_x);
    let min_y = work.top + margin;
    let max_y = (work.bottom - margin - size.1).max(min_y);

    // Prefer opening above the cursor (typical bottom taskbar), falling back below if near top.
    let x = if cursor.x + size.0 <= work.right - margin {
        cursor.x
    } else {
        cursor.x - size.0
    };
    let y = if cursor.y - size.1 >= work.top + margin {
        cursor.y - size.1
    } else {
        cursor.y
    };
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: attached for the lifetime of `TrayMenu`.
    if let Some(menu) = unsafe { attached::<TrayMenu>(window) } {
        let (x, y) = (
            i32::from(lparam.0 as i16),
            i32::from((lparam.0 >> 16) as i16),
        );
        match message {
            WM_MOUSEMOVE => {
                menu.on_mouse_move(x, y);
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                menu.on_mouse_leave();
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                if let Some(idx) = menu.item_at(x, y) {
                    menu.activate_index(idx);
                } else {
                    menu.hide();
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                menu.on_key_down(wparam.0 as u16);
                return LRESULT(0);
            }
            WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => {
                menu.hide();
                return LRESULT(0);
            }
            _ => {}
        }
    }
    // SAFETY: default window handling.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_tray_popup_inside_monitor_work_area() {
        let work = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        };
        // Bottom-right taskbar click opens above and to the left cleanly inside work area.
        let (x, y) = place_popup(POINT { x: 1860, y: 1055 }, (286, 360), work, 8);
        assert!(x >= 8 && x + 286 <= 1912);
        assert!(y >= 8 && y + 360 <= 1032);

        // Top-left taskbar click opens below and inside work area.
        let (x2, y2) = place_popup(POINT { x: 4, y: 10 }, (286, 360), work, 8);
        assert_eq!(x2, 8);
        assert!(y2 >= 8 && y2 + 360 <= 1032);
    }
}
