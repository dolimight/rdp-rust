//! Translates Windows touch and pen pointer messages (`WM_POINTER*`) into MS-RDPEI PDUs.

use std::collections::HashMap;
use std::time::Instant;

use ironrdp_client::rdp::RdpInputEvent;
use ironrdp_rdpei::RdpeiInputState;
use ironrdp_rdpei::pdu::{
    PenContact, PenContactFlags, PenEventPdu, PenFlags, PenFrame, TouchContact, TouchContactFlags,
    TouchEventPdu, TouchFrame,
};
use windows::Win32::Foundation::{HWND, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::Pointer::{
    GetPointerPenInfo, GetPointerTouchInfo, GetPointerType, POINTER_FLAG_CANCELED,
    POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP,
    POINTER_PEN_INFO, POINTER_TOUCH_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    POINTER_INPUT_TYPE, PT_PEN, PT_TOUCH, WM_POINTERCAPTURECHANGED, WM_POINTERDOWN, WM_POINTERUP,
    WM_POINTERUPDATE,
};

// Standard Win32 pointer masks and pen flags from `winuser.h`.
const TOUCH_MASK_CONTACTAREA: u32 = 0x0000_0001;
const TOUCH_MASK_ORIENTATION: u32 = 0x0000_0002;
const TOUCH_MASK_PRESSURE: u32 = 0x0000_0004;
const PEN_FLAG_BARREL: u32 = 0x0000_0001;
const PEN_FLAG_INVERTED: u32 = 0x0000_0002;
const PEN_FLAG_ERASER: u32 = 0x0000_0004;
const PEN_MASK_PRESSURE: u32 = 0x0000_0001;
const PEN_MASK_ROTATION: u32 = 0x0000_0002;
const PEN_MASK_TILT_X: u32 = 0x0000_0004;
const PEN_MASK_TILT_Y: u32 = 0x0000_0008;

use crate::view::View;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactPhase {
    Down,
    Update,
    Up,
    Canceled,
}

#[derive(Clone, Copy, Debug)]
pub struct TouchSample {
    pub pointer_id: u32,
    pub x: i32,
    pub y: i32,
    pub phase: ContactPhase,
    pub in_range: bool,
    pub in_contact: bool,
    pub contact_rect: Option<(i16, i16, i16, i16)>,
    pub orientation: Option<u32>,
    pub pressure: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct PenSample {
    pub pointer_id: u32,
    pub x: i32,
    pub y: i32,
    pub phase: ContactPhase,
    pub in_range: bool,
    pub in_contact: bool,
    pub pen_flags: PenFlags,
    pub pressure: Option<u32>,
    pub rotation: Option<u16>,
    pub tilt_x: Option<i16>,
    pub tilt_y: Option<i16>,
}

/// Tracks active touch and pen contacts and emits legal MS-RDPEI frames.
pub struct PointerTracker {
    started: Instant,
    active_touch: HashMap<u32, (u8, i32, i32)>,
    active_pen: HashMap<u32, (u8, i32, i32)>,
}

impl Default for PointerTracker {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            active_touch: HashMap::new(),
            active_pen: HashMap::new(),
        }
    }
}

impl PointerTracker {
    fn encode_time(&self) -> u32 {
        self.started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32
    }

    fn alloc_id(active: &HashMap<u32, (u8, i32, i32)>, max: u8) -> Option<u8> {
        (0..max).find(|candidate| !active.values().any(|(id, _, _)| id == candidate))
    }

    pub fn touch(&mut self, sample: TouchSample) -> Option<TouchEventPdu> {
        let contact_id = match sample.phase {
            ContactPhase::Down => {
                let id = self
                    .active_touch
                    .get(&sample.pointer_id)
                    .map(|(id, _, _)| *id)
                    .or_else(|| Self::alloc_id(&self.active_touch, 10))?;
                self.active_touch
                    .insert(sample.pointer_id, (id, sample.x, sample.y));
                id
            }
            ContactPhase::Update => {
                let entry = self.active_touch.get_mut(&sample.pointer_id)?;
                entry.1 = sample.x;
                entry.2 = sample.y;
                entry.0
            }
            ContactPhase::Up | ContactPhase::Canceled => {
                self.active_touch.remove(&sample.pointer_id)?.0
            }
        };

        let flags = match sample.phase {
            ContactPhase::Down => {
                TouchContactFlags::DOWN | TouchContactFlags::INRANGE | TouchContactFlags::INCONTACT
            }
            ContactPhase::Update => {
                if sample.in_contact {
                    TouchContactFlags::UPDATE
                        | TouchContactFlags::INRANGE
                        | TouchContactFlags::INCONTACT
                } else if sample.in_range {
                    TouchContactFlags::UPDATE | TouchContactFlags::INRANGE
                } else {
                    TouchContactFlags::UPDATE
                }
            }
            ContactPhase::Up => {
                if sample.in_range {
                    TouchContactFlags::UP | TouchContactFlags::INRANGE
                } else {
                    TouchContactFlags::UP
                }
            }
            ContactPhase::Canceled => TouchContactFlags::UP | TouchContactFlags::CANCELED,
        };

        let mut contact = TouchContact::new(contact_id, sample.x, sample.y, flags);
        if let Some((l, t, r, b)) = sample.contact_rect {
            contact = contact.with_contact_rect(l, t, r, b);
        }
        if let Some(orientation) = sample.orientation {
            contact = contact.with_orientation(orientation);
        }
        if let Some(pressure) = sample.pressure {
            contact = contact.with_pressure(pressure);
        }

        Some(TouchEventPdu::new(
            self.encode_time(),
            vec![TouchFrame::new(0, vec![contact])],
        ))
    }

    pub fn pen(&mut self, sample: PenSample, multipen: bool) -> Option<PenEventPdu> {
        let max_pens = if multipen { 4 } else { 1 };
        let device_id = match sample.phase {
            ContactPhase::Down => {
                let id = self
                    .active_pen
                    .get(&sample.pointer_id)
                    .map(|(id, _, _)| *id)
                    .or_else(|| Self::alloc_id(&self.active_pen, max_pens))?;
                self.active_pen
                    .insert(sample.pointer_id, (id, sample.x, sample.y));
                id
            }
            ContactPhase::Update => {
                if let Some(entry) = self.active_pen.get_mut(&sample.pointer_id) {
                    entry.1 = sample.x;
                    entry.2 = sample.y;
                    entry.0
                } else if sample.in_range {
                    let id = Self::alloc_id(&self.active_pen, max_pens)?;
                    self.active_pen
                        .insert(sample.pointer_id, (id, sample.x, sample.y));
                    id
                } else {
                    return None;
                }
            }
            ContactPhase::Up | ContactPhase::Canceled => {
                self.active_pen.remove(&sample.pointer_id)?.0
            }
        };

        let flags = match sample.phase {
            ContactPhase::Down => {
                PenContactFlags::DOWN | PenContactFlags::INRANGE | PenContactFlags::INCONTACT
            }
            ContactPhase::Update => {
                if sample.in_contact {
                    PenContactFlags::UPDATE | PenContactFlags::INRANGE | PenContactFlags::INCONTACT
                } else if sample.in_range {
                    PenContactFlags::UPDATE | PenContactFlags::INRANGE
                } else {
                    PenContactFlags::UPDATE
                }
            }
            ContactPhase::Up => {
                if sample.in_range {
                    PenContactFlags::UP | PenContactFlags::INRANGE
                } else {
                    PenContactFlags::UP
                }
            }
            ContactPhase::Canceled => PenContactFlags::UP | PenContactFlags::CANCELED,
        };

        let mut contact = PenContact::new(device_id, sample.x, sample.y, flags);
        if !sample.pen_flags.is_empty() {
            contact = contact.with_pen_flags(sample.pen_flags);
        }
        if let Some(pressure) = sample.pressure {
            contact = contact.with_pressure(pressure);
        }
        if let Some(rotation) = sample.rotation {
            contact = contact.with_rotation(rotation);
        }
        if let (Some(tilt_x), Some(tilt_y)) = (sample.tilt_x, sample.tilt_y) {
            contact = contact.with_tilt(tilt_x, tilt_y);
        }

        Some(PenEventPdu::new(
            self.encode_time(),
            vec![PenFrame::new(0, vec![contact])],
        ))
    }

    /// Cancels all active touch and pen contacts (e.g. when the session window loses focus).
    pub fn cancel_all(&mut self) -> Vec<RdpInputEvent> {
        let mut events = Vec::new();
        let now = self.encode_time();
        if !self.active_touch.is_empty() {
            let contacts: Vec<TouchContact> = self
                .active_touch
                .drain()
                .map(|(_, (id, x, y))| {
                    TouchContact::new(
                        id,
                        x,
                        y,
                        TouchContactFlags::UP | TouchContactFlags::CANCELED,
                    )
                })
                .collect();
            events.push(RdpInputEvent::Touch(TouchEventPdu::new(
                now,
                vec![TouchFrame::new(0, contacts)],
            )));
        }
        if !self.active_pen.is_empty() {
            let contacts: Vec<PenContact> = self
                .active_pen
                .drain()
                .map(|(_, (id, x, y))| {
                    PenContact::new(id, x, y, PenContactFlags::UP | PenContactFlags::CANCELED)
                })
                .collect();
            events.push(RdpInputEvent::Pen(PenEventPdu::new(
                now,
                vec![PenFrame::new(0, contacts)],
            )));
        }
        events
    }
}

/// Reads a `WM_POINTER*` message and produces an RDPEI event when the server accepts that input
/// type. Returns `None` for mouse/unsupported pointers so Windows keeps emulating mouse input.
pub fn translate_pointer_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    state: RdpeiInputState,
    view: View,
    tracker: &mut PointerTracker,
) -> Option<RdpInputEvent> {
    if state.suspended {
        return None;
    }
    let pointer_id = (wparam.0 & 0xFFFF) as u32;
    let mut kind = POINTER_INPUT_TYPE::default();
    // SAFETY: plain query for the pointer referenced by this window message.
    if unsafe { GetPointerType(pointer_id, &mut kind) }.is_err() {
        return None;
    }

    let phase_from = |flags: windows::Win32::UI::Input::Pointer::POINTER_FLAGS| {
        if message == WM_POINTERCAPTURECHANGED || flags.contains(POINTER_FLAG_CANCELED) {
            ContactPhase::Canceled
        } else if message == WM_POINTERDOWN || flags.contains(POINTER_FLAG_DOWN) {
            ContactPhase::Down
        } else if message == WM_POINTERUP || flags.contains(POINTER_FLAG_UP) {
            ContactPhase::Up
        } else {
            ContactPhase::Update
        }
    };

    if kind == PT_TOUCH && state.touch {
        let mut info = POINTER_TOUCH_INFO::default();
        // SAFETY: plain query for a touch pointer ID.
        if unsafe { GetPointerTouchInfo(pointer_id, &mut info) }.is_err() {
            return None;
        }
        let mut pt = info.pointerInfo.ptPixelLocation;
        // SAFETY: converts screen coords to client coords for `window`.
        let _ = unsafe { ScreenToClient(window, &mut pt) };
        let (rx, ry) = view.to_remote(pt.x, pt.y);
        let flags = info.pointerInfo.pointerFlags;
        let contact_rect = if (info.touchMask & TOUCH_MASK_CONTACTAREA) != 0 {
            let mut tl = POINT {
                x: info.rcContact.left,
                y: info.rcContact.top,
            };
            let mut br = POINT {
                x: info.rcContact.right,
                y: info.rcContact.bottom,
            };
            // SAFETY: converts screen coords to client coords.
            unsafe {
                let _ = ScreenToClient(window, &mut tl);
                let _ = ScreenToClient(window, &mut br);
            }
            let (rl, rt) = view.to_remote(tl.x, tl.y);
            let (rr, rb) = view.to_remote(br.x, br.y);
            let dx_l = (i32::from(rl) - i32::from(rx))
                .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            let dy_t = (i32::from(rt) - i32::from(ry))
                .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            let dx_r = (i32::from(rr) - i32::from(rx))
                .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            let dy_b = (i32::from(rb) - i32::from(ry))
                .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            Some((dx_l, dy_t, dx_r, dy_b))
        } else {
            None
        };
        let sample = TouchSample {
            pointer_id,
            x: i32::from(rx),
            y: i32::from(ry),
            phase: phase_from(flags),
            in_range: flags.contains(POINTER_FLAG_INRANGE),
            in_contact: flags.contains(POINTER_FLAG_INCONTACT),
            contact_rect,
            orientation: ((info.touchMask & TOUCH_MASK_ORIENTATION) != 0)
                .then_some(info.orientation.min(359)),
            pressure: ((info.touchMask & TOUCH_MASK_PRESSURE) != 0)
                .then_some(info.pressure.min(1024)),
        };
        return tracker.touch(sample).map(RdpInputEvent::Touch);
    }

    if kind == PT_PEN && state.pen {
        let mut info = POINTER_PEN_INFO::default();
        // SAFETY: plain query for a pen pointer ID.
        if unsafe { GetPointerPenInfo(pointer_id, &mut info) }.is_err() {
            return None;
        }
        let mut pt = info.pointerInfo.ptPixelLocation;
        // SAFETY: converts screen coords to client coords for `window`.
        let _ = unsafe { ScreenToClient(window, &mut pt) };
        let (rx, ry) = view.to_remote(pt.x, pt.y);
        let flags = info.pointerInfo.pointerFlags;
        let mut pen_flags = PenFlags::empty();
        if (info.penFlags & PEN_FLAG_BARREL) != 0 {
            pen_flags.insert(PenFlags::BARREL_PRESSED);
        }
        if (info.penFlags & PEN_FLAG_ERASER) != 0 {
            pen_flags.insert(PenFlags::ERASER_PRESSED);
        }
        if (info.penFlags & PEN_FLAG_INVERTED) != 0 {
            pen_flags.insert(PenFlags::INVERTED);
        }
        let sample = PenSample {
            pointer_id,
            x: i32::from(rx),
            y: i32::from(ry),
            phase: phase_from(flags),
            in_range: flags.contains(POINTER_FLAG_INRANGE),
            in_contact: flags.contains(POINTER_FLAG_INCONTACT),
            pen_flags,
            pressure: ((info.penMask & PEN_MASK_PRESSURE) != 0).then_some(info.pressure.min(1024)),
            rotation: ((info.penMask & PEN_MASK_ROTATION) != 0)
                .then_some(info.rotation.min(359) as u16),
            tilt_x: ((info.penMask & PEN_MASK_TILT_X) != 0)
                .then_some(info.tiltX.clamp(-90, 90) as i16),
            tilt_y: ((info.penMask & PEN_MASK_TILT_Y) != 0)
                .then_some(info.tiltY.clamp(-90, 90) as i16),
        };
        return tracker.pen(sample, state.multipen).map(RdpInputEvent::Pen);
    }

    let _ = WM_POINTERUPDATE;
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_lifecycle_emits_legal_rdpei_flags() {
        let mut tracker = PointerTracker::default();
        let down = tracker
            .touch(TouchSample {
                pointer_id: 42,
                x: 100,
                y: 200,
                phase: ContactPhase::Down,
                in_range: true,
                in_contact: true,
                contact_rect: Some((-4, -4, 4, 4)),
                orientation: Some(90),
                pressure: Some(512),
            })
            .unwrap();
        let contact = &down.frames[0].contacts[0];
        assert!(contact.contact_flags.is_legal());
        assert_eq!(contact.contact_id, 0);

        let moved = tracker
            .touch(TouchSample {
                pointer_id: 42,
                x: 120,
                y: 210,
                phase: ContactPhase::Update,
                in_range: true,
                in_contact: true,
                contact_rect: None,
                orientation: None,
                pressure: None,
            })
            .unwrap();
        assert!(moved.frames[0].contacts[0].contact_flags.is_legal());

        let up = tracker
            .touch(TouchSample {
                pointer_id: 42,
                x: 120,
                y: 210,
                phase: ContactPhase::Up,
                in_range: false,
                in_contact: false,
                contact_rect: None,
                orientation: None,
                pressure: None,
            })
            .unwrap();
        assert!(up.frames[0].contacts[0].contact_flags.is_legal());
        assert!(tracker.cancel_all().is_empty());
    }

    #[test]
    fn pen_pressure_tilt_and_cancel_all_work() {
        let mut tracker = PointerTracker::default();
        let pdu = tracker
            .pen(
                PenSample {
                    pointer_id: 7,
                    x: 300,
                    y: 400,
                    phase: ContactPhase::Down,
                    in_range: true,
                    in_contact: true,
                    pen_flags: PenFlags::BARREL_PRESSED,
                    pressure: Some(800),
                    rotation: Some(45),
                    tilt_x: Some(-15),
                    tilt_y: Some(20),
                },
                false,
            )
            .unwrap();
        let c = &pdu.frames[0].contacts[0];
        assert!(c.contact_flags.is_legal());
        assert_eq!(c.fields.pressure, Some(800));
        assert_eq!(c.fields.tilt_x, Some(-15));

        let cancelled = tracker.cancel_all();
        assert_eq!(cancelled.len(), 1);
        assert!(tracker.cancel_all().is_empty());
    }
}
