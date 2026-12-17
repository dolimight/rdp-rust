//! The box in the middle of the session window that tells what the connection is doing.

use crate::motion;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer, WM_TIMER};
const TIMER_PROGRESS: usize = 1;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, HBRUSH, InvalidateRect, PAINTSTRUCT};
use windows::Win32::UI::Controls::{
    CDDS_PREPAINT, CDIS_FOCUS, CDIS_HOT, CDIS_SELECTED, CDRF_DODEFAULT, CDRF_SKIPDEFAULT,
    NM_CUSTOMDRAW, NMCUSTOMDRAW, NMCUSTOMDRAW_DRAW_STATE_FLAGS, NMHDR,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetParent,
    GetWindowTextLengthW, GetWindowTextW, HMENU, HWND_TOP, IDC_ARROW, IsChild, IsDialogMessageW,
    LoadCursorW, MSG, SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SendMessageW, SetWindowPos,
    SetWindowTextW, ShowWindow, WINDOW_STYLE, WM_COMMAND, WM_ERASEBKGND, WM_NOTIFY, WM_PAINT,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_CONTROLPARENT, WS_TABSTOP,
};
use windows::core::{PCWSTR, w};

use crate::paint::{Align, Area, Painter, Theme};
use crate::win::{
    Class, attach, attached, create_window, detach, from_wide, instance, scale, wide,
};

// In pixels at 96 DPI.
const WIDTH: f32 = 440.0;
const MARGIN: f32 = 20.0;
const TEXT_SIZE: f32 = 14.0;
const GAP: f32 = 4.0;
const BUTTON: (i32, i32) = (108, 32);

pub struct Panel {
    window: HWND,
    buttons: [HWND; 2],
    painter: Rc<Painter>,
    text: RefCell<String>,
    visible: Cell<bool>,
    started: Cell<Option<Instant>>,
    busy: Cell<bool>,
}

impl Panel {
    /// The parent gets `WM_COMMAND` with the number of the button, 0 or 1.
    pub fn new(parent: HWND, painter: Rc<Painter>) -> windows::core::Result<Box<Self>> {
        // SAFETY: plain calls; the strings are static.
        let (window, buttons) = unsafe {
            let window = create_window(Class {
                name: w!("rdp-rust.panel"),
                procedure,
                icon: Default::default(),
                cursor: LoadCursorW(None, IDC_ARROW)?,
                background: HBRUSH::default(),
                title: "",
                style: WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                ex_style: WS_EX_CONTROLPARENT,
                parent: Some(parent),
            })?;
            let button = |id: usize, style: i32| {
                CreateWindowExW(
                    Default::default(),
                    w!("BUTTON"),
                    PCWSTR::null(),
                    WS_CHILD | WS_TABSTOP | WINDOW_STYLE(style as u32),
                    0,
                    0,
                    0,
                    0,
                    Some(window),
                    Some(HMENU(id as _)),
                    Some(instance()),
                    None,
                )
            };
            (window, [button(0, BS_DEFPUSHBUTTON)?, button(1, 0)?])
        };
        let panel = Box::new(Self {
            window,
            buttons,
            painter,
            text: RefCell::default(),
            visible: Cell::new(false),
            started: Cell::default(),
            busy: Cell::default(),
        });
        attach(window, &*panel);
        Ok(panel)
    }

    pub fn show(&self, text: &str, buttons: &[&str]) {
        self.text.replace(text.to_owned());
        let had_focus = self.has_focus();
        // SAFETY: the windows live as long as `self`, and the strings outlive the calls.
        unsafe {
            for (index, window) in self.buttons.into_iter().enumerate() {
                let label = wide(buttons.get(index).unwrap_or(&""));
                let _ = SetWindowTextW(window, PCWSTR(label.as_ptr()));
                let _ = ShowWindow(
                    window,
                    if index < buttons.len() {
                        SW_SHOWNA
                    } else {
                        SW_HIDE
                    },
                );
            }
            self.busy.set(buttons == ["Cancel"]);
            let _ = KillTimer(Some(self.window), TIMER_PROGRESS);
            self.started.set(None);
            if motion::enabled() && SetTimer(Some(self.window), TIMER_PROGRESS, 32, None) != 0 {
                self.started.set(Some(Instant::now()));
            }
            self.visible.set(true);
            self.layout();
            let _ = ShowWindow(self.window, SW_SHOWNA);
            let _ = InvalidateRect(Some(self.window), None, true);
            if had_focus || GetParent(self.window).is_ok_and(|parent| GetFocus() == parent) {
                let _ = SetFocus(Some(self.buttons[0]));
            }
        }
    }

    pub fn hide(&self) {
        if !self.visible.replace(false) {
            return;
        }
        let had_focus = self.has_focus();
        // SAFETY: the windows live as long as `self`.
        unsafe {
            self.started.set(None);
            let _ = KillTimer(Some(self.window), TIMER_PROGRESS);
            let _ = ShowWindow(self.window, SW_HIDE);
            if had_focus && let Ok(parent) = GetParent(self.window) {
                let _ = SetFocus(Some(parent));
            }
        }
    }

    fn has_focus(&self) -> bool {
        // SAFETY: plain queries.
        unsafe { IsChild(self.window, GetFocus()).as_bool() }
    }

    /// Centers the panel in its parent. Call when the parent's size or DPI changed.
    pub fn layout(&self) {
        if !self.visible.get() {
            return;
        }
        // SAFETY: the windows live as long as `self`.
        unsafe {
            let dpi = GetDpiForWindow(self.window);
            let length = |value| scale(value, dpi);
            let Ok(parent) = GetParent(self.window) else {
                return;
            };
            let mut outer = RECT::default();
            let _ = GetClientRect(parent, &mut outer);

            let margin = length(MARGIN as i32);
            let width = length(WIDTH as i32).min(outer.right).max(2 * margin + 1);
            let text_width = (width - 2 * margin) as f32 * 96.0 / dpi as f32;
            let (heading, details) = self.heights(text_width);
            let text_height = heading + details;
            let (button_width, button_height) = (length(BUTTON.0), length(BUTTON.1));
            let top = 2 * margin + length(text_height as i32);
            let height = top + button_height + margin;
            for (index, button) in self.buttons.into_iter().enumerate() {
                // The first button sits at the right edge, like in the dialogs, and the second one
                // to its left.
                let place = index as i32 + 1;
                let left = width - margin - place * button_width - (place - 1) * length(8);
                let _ = SetWindowPos(
                    button,
                    None,
                    left,
                    top,
                    button_width,
                    button_height,
                    SWP_NOACTIVATE,
                );
            }
            let (left, top) = (
                (outer.right - width) / 2,
                ((outer.bottom - height) / 2).max(0),
            );
            let _ = SetWindowPos(
                self.window,
                Some(HWND_TOP),
                left,
                top,
                width,
                height,
                SWP_NOACTIVATE,
            );
            let _ = InvalidateRect(Some(self.window), None, true);
        }
    }

    /// The first line of the text, and what follows it.
    fn parts(text: &str) -> (&str, &str) {
        let (heading, details) = text.split_once('\n').unwrap_or((text, ""));
        (heading, details.trim())
    }

    /// The heights of both parts of the text, with the gap between them.
    fn heights(&self, width: f32) -> (f32, f32) {
        let text = self.text.borrow();
        let (heading, details) = Self::parts(&text);
        let height = |text, align| self.painter.measure(text, TEXT_SIZE, width, align).1;
        let details = match details {
            "" => 0.0,
            details => GAP + height(details, Align::Wrap),
        };
        (height(heading, Align::Heading), details)
    }

    /// Lets Tab, Enter and Escape work. Returns whether the message was used.
    pub fn handle_message(&self, message: &MSG) -> bool {
        // SAFETY: the window lives as long as `self`.
        self.visible.get() && unsafe { IsDialogMessageW(self.window, message).as_bool() }
    }

    fn paint(&self) {
        let mut paint = PAINTSTRUCT::default();
        let (theme, mut area) = (Theme::current(), RECT::default());
        // SAFETY: called for WM_PAINT.
        unsafe {
            let context = BeginPaint(self.window, &mut paint);
            let _ = GetClientRect(self.window, &mut area);
            let dpi = GetDpiForWindow(self.window);
            let unit = 96.0 / dpi as f32;
            let picture = self
                .painter
                .draw((area.right, area.bottom), dpi, |graphics| {
                    let whole = Area::new(
                        0.0,
                        0.0,
                        area.right as f32 * unit,
                        area.bottom as f32 * unit,
                    );
                    graphics.fill(whole, 0.0, theme.background);
                    graphics.outline(whole, 0.0, theme.border);
                    let text = self.text.borrow();
                    let (heading, details) = Self::parts(&text);
                    let mut area = whole.inset(MARGIN);
                    area.top += 4. * (1. - motion::progress(self.started.get(), 180));
                    if self.busy.get()
                        && let Some(start) = self.started.get()
                    {
                        let phase = start.elapsed().as_secs_f32() * 3.5;
                        let length = area.width * 0.23;
                        let offset = (area.width - length) * (1. - phase.cos()) * 0.5;
                        graphics.fill(
                            Area::new(area.left + offset, 6., length, 2.),
                            1.,
                            theme.accent,
                        );
                    }
                    graphics.text(heading, area, TEXT_SIZE, theme.foreground, Align::Heading);
                    let top = self.heights(area.width).0 + GAP;
                    let below = Area {
                        top: area.top + top,
                        height: area.height - top,
                        ..area
                    };
                    graphics.text(details, below, TEXT_SIZE, theme.muted, Align::Wrap);
                });
            match picture {
                Ok(picture) => picture.copy_to(context, 0, 0),
                Err(error) => tracing::warn!(%error, "Unable to draw the status panel"),
            }
            let _ = EndPaint(self.window, &paint);
        }
    }

    /// Draws a button over the standard one, which keeps doing everything else.
    fn paint_button(&self, details: &NMCUSTOMDRAW) -> u32 {
        if details.dwDrawStage != CDDS_PREPAINT {
            return CDRF_DODEFAULT;
        }
        let mut label = [0; 64];
        // SAFETY: plain queries on an existing button.
        let dpi = unsafe {
            GetWindowTextW(details.hdr.hwndFrom, &mut label);
            GetDpiForWindow(self.window)
        };
        let theme = Theme::current();
        let is = |state: NMCUSTOMDRAW_DRAW_STATE_FLAGS| details.uItemState.contains(state);
        let size = (
            details.rc.right - details.rc.left,
            details.rc.bottom - details.rc.top,
        );
        let unit = 96.0 / dpi as f32;
        let picture = self.painter.draw(size, dpi, |graphics| {
            let whole = Area::new(0.0, 0.0, size.0 as f32 * unit, size.1 as f32 * unit);
            graphics.fill(whole, 0.0, theme.background);
            let first = details.hdr.hwndFrom == self.buttons[0] && has_text(self.buttons[1]);
            let (fill, text) = match (first, is(CDIS_HOT) || is(CDIS_SELECTED)) {
                (true, false) => (theme.foreground, theme.background),
                (true, true) => (theme.muted, theme.background),
                (false, false) => (theme.button, theme.foreground),
                (false, true) => (theme.hover, theme.foreground),
            };
            graphics.fill(whole, 6.0, fill);
            if !first || is(CDIS_FOCUS) {
                graphics.outline(
                    whole,
                    6.0,
                    if is(CDIS_FOCUS) {
                        theme.muted
                    } else {
                        theme.button_border
                    },
                );
            }
            graphics.text(&from_wide(&label), whole, TEXT_SIZE, text, Align::Center);
        });
        match picture {
            Ok(picture) => {
                picture.copy_to(details.hdc, details.rc.left, details.rc.top);
                CDRF_SKIPDEFAULT
            }
            Err(_) => CDRF_DODEFAULT,
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        detach(self.window);
        // SAFETY: the window belongs to this thread. It may be gone with its parent.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

fn has_text(window: HWND) -> bool {
    // SAFETY: plain query.
    unsafe { GetWindowTextLengthW(window) > 0 }
}

extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: only `Panel::new` attaches state to this class, and `drop` detaches it.
    unsafe {
        match message {
            WM_COMMAND if lparam.0 != 0 => {
                if let Ok(parent) = GetParent(window) {
                    SendMessageW(parent, WM_COMMAND, Some(wparam), Some(lparam));
                }
                return LRESULT(0);
            }
            // Escape presses the last button, which is Cancel or Close.
            WM_COMMAND if wparam.0 == 2 => {
                if let (Ok(parent), Some(panel)) = (GetParent(window), attached::<Panel>(window)) {
                    let last = usize::from(has_text(panel.buttons[1]));
                    SendMessageW(
                        parent,
                        WM_COMMAND,
                        Some(WPARAM(last)),
                        Some(LPARAM(panel.buttons[last].0 as isize)),
                    );
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_PROGRESS => {
                if let Some(panel) = attached::<Panel>(window) {
                    if !motion::enabled()
                        || (!panel.busy.get() && motion::progress(panel.started.get(), 180) >= 1.)
                    {
                        let _ = KillTimer(Some(window), TIMER_PROGRESS);
                        panel.started.set(None);
                    }
                    let _ = InvalidateRect(Some(window), None, false);
                }
                return LRESULT(0);
            }
            WM_PAINT => {
                if let Some(panel) = attached::<Panel>(window) {
                    panel.paint();
                    return LRESULT(0);
                }
            }
            WM_NOTIFY => {
                if let Some(panel) = attached::<Panel>(window)
                    && (*(lparam.0 as *const NMHDR)).code == NM_CUSTOMDRAW
                {
                    return LRESULT(
                        panel.paint_button(&*(lparam.0 as *const NMCUSTOMDRAW)) as isize
                    );
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            _ => {}
        }
        DefWindowProcW(window, message, wparam, lparam)
    }
}
