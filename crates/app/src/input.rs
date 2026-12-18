//! Turns keyboard and mouse messages into RDP input.

use std::collections::VecDeque;

use crate::streams::Metrics;
use ironrdp_client::rdp::{RdpInputEvent, RdpInputSender};
use ironrdp_pdu::input::fast_path::{FastPathInputEvent, KeyboardFlags, SynchronizeFlags};
use ironrdp_pdu::input::mouse::PointerFlags;
use ironrdp_pdu::input::mouse_x::PointerXFlags;
use ironrdp_pdu::input::{MousePdu, MouseXPdu};
use smallvec::smallvec;
use std::sync::{Arc, Mutex, atomic::Ordering::Relaxed};
use std::time::Instant;
use tokio::sync::Notify;

pub const VK_CANCEL: u16 = 0x03;
pub const VK_PAUSE: u16 = 0x13;
pub const VK_SNAPSHOT: u16 = 0x2C;
pub const VK_NUMLOCK: u16 = 0x90;

const CONTROL: u8 = 0x1D;
const ALT: u8 = 0x38;
const RIGHT_SHIFT: u8 = 0x36;
const ENTER: u8 = 0x1C;
const TAB: u8 = 0x0F;
const END: u8 = 0x4F;
const DELETE: u8 = 0x53;
const PRINT_SCREEN: u8 = 0x37;
const PAUSE_SECOND: u8 = 0x45;
const BREAK: u8 = 0x46;

const DOWN: KeyboardFlags = KeyboardFlags::empty();
const EXTENDED: KeyboardFlags = KeyboardFlags::EXTENDED;
const RELEASE: KeyboardFlags = KeyboardFlags::RELEASE;

/// One key transition as Windows reports it.
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub virtual_key: u16,
    pub scan_code: u8,
    pub extended: bool,
    pub up: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum KeyAction {
    Send(Vec<FastPathInputEvent>),
    ToggleFullScreen,
}

/// The keys the remote computer believes are down.
#[derive(Default)]
pub struct Keyboard {
    held: Vec<(u8, KeyboardFlags)>,
    print_screen_sent: bool,
    /// End is down and stands for Delete.
    end_is_delete: bool,
}

impl Keyboard {
    pub fn key(&mut self, key: Key) -> KeyAction {
        let mut events = Vec::new();
        let mut code = key.scan_code;
        let mut flags = if key.extended { EXTENDED } else { DOWN };
        match key.virtual_key {
            VK_PAUSE | VK_CANCEL if self.holds(CONTROL) && self.holds(ALT) => {
                return if key.up {
                    KeyAction::Send(events)
                } else {
                    KeyAction::ToggleFullScreen
                };
            }
            VK_PAUSE => {
                // Pause is a sequence of two keys, and the keyboard never reports its release.
                if !key.up {
                    for release in [DOWN, RELEASE] {
                        events.push(FastPathInputEvent::KeyboardEvent(
                            KeyboardFlags::EXTENDED1 | release,
                            CONTROL,
                        ));
                        events.push(FastPathInputEvent::KeyboardEvent(release, PAUSE_SECOND));
                    }
                }
                return KeyAction::Send(events);
            }
            VK_SNAPSHOT => {
                // Window messages report only the release, and its code can differ from the press.
                if !key.up || !self.print_screen_sent {
                    events.push(FastPathInputEvent::KeyboardEvent(EXTENDED, PRINT_SCREEN));
                    events.push(FastPathInputEvent::KeyboardEvent(
                        EXTENDED | RELEASE,
                        PRINT_SCREEN,
                    ));
                }
                self.print_screen_sent = !key.up;
                return KeyAction::Send(events);
            }
            VK_CANCEL => (code, flags) = (BREAK, EXTENDED),
            // Windows sets the extended flag for Num Lock and, in a hook, for Right Shift.
            VK_NUMLOCK => flags = DOWN,
            _ if code == RIGHT_SHIFT => flags = DOWN,
            _ => {}
        }
        // Ctrl+Alt+End stands for Ctrl+Alt+Del, which Windows keeps for itself.
        if code == END && key.extended {
            if !key.up {
                self.end_is_delete = self.holds(CONTROL) && self.holds(ALT);
            }
            if self.end_is_delete {
                code = DELETE;
            }
        }
        if code == 0 {
            return KeyAction::Send(events);
        }
        let position = self.held.iter().position(|held| *held == (code, flags));
        if key.up {
            // A release without a press belongs to a key that went down in another window.
            if let Some(position) = position {
                self.held.remove(position);
                events.push(FastPathInputEvent::KeyboardEvent(flags | RELEASE, code));
            }
        } else {
            if position.is_none() {
                self.held.push((code, flags));
            }
            events.push(FastPathInputEvent::KeyboardEvent(flags, code));
        }
        KeyAction::Send(events)
    }

    /// Either of the two keys that share a code.
    fn holds(&self, code: u8) -> bool {
        self.held.iter().any(|(held, _)| *held == code)
    }

    pub fn release_all(&mut self) -> Vec<FastPathInputEvent> {
        self.print_screen_sent = false;
        self.held
            .drain(..)
            .map(|(code, flags)| FastPathInputEvent::KeyboardEvent(flags | RELEASE, code))
            .collect()
    }
}

pub fn unicode(unit: u16) -> [FastPathInputEvent; 2] {
    [DOWN, RELEASE].map(|flags| FastPathInputEvent::UnicodeKeyboardEvent(flags, unit))
}

/// Translates clipboard text into remote keystrokes (Enter for newlines, Tab for tabs, and
/// Unicode keyboard events for all other characters). Useful on Windows lock screens, UAC
/// prompts, and Hyper-V consoles where clipboard redirection is blocked.
pub fn type_text(text: &str) -> Vec<FastPathInputEvent> {
    const MAX_CHARS: usize = 4096;
    let mut events = Vec::new();
    for ch in text.chars().take(MAX_CHARS) {
        match ch {
            '\r' => {}
            '\n' => {
                events.push(FastPathInputEvent::KeyboardEvent(DOWN, ENTER));
                events.push(FastPathInputEvent::KeyboardEvent(RELEASE, ENTER));
            }
            '\t' => {
                events.push(FastPathInputEvent::KeyboardEvent(DOWN, TAB));
                events.push(FastPathInputEvent::KeyboardEvent(RELEASE, TAB));
            }
            other => {
                let mut buf = [0u16; 2];
                for unit in other.encode_utf16(&mut buf).iter().copied() {
                    events.extend(unicode(unit));
                }
            }
        }
    }
    events
}

/// Synthetic Ctrl+Alt+Delete sequence for the toolbar and system menu.
pub fn ctrl_alt_delete() -> [FastPathInputEvent; 6] {
    [
        FastPathInputEvent::KeyboardEvent(DOWN, CONTROL),
        FastPathInputEvent::KeyboardEvent(DOWN, ALT),
        FastPathInputEvent::KeyboardEvent(EXTENDED, DELETE),
        FastPathInputEvent::KeyboardEvent(EXTENDED | RELEASE, DELETE),
        FastPathInputEvent::KeyboardEvent(RELEASE, ALT),
        FastPathInputEvent::KeyboardEvent(RELEASE, CONTROL),
    ]
}

pub fn toggle_keys(scroll: bool, num: bool, caps: bool) -> FastPathInputEvent {
    let mut flags = SynchronizeFlags::empty();
    flags.set(SynchronizeFlags::SCROLL_LOCK, scroll);
    flags.set(SynchronizeFlags::NUM_LOCK, num);
    flags.set(SynchronizeFlags::CAPS_LOCK, caps);
    FastPathInputEvent::SyncEvent(flags)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Default)]
pub struct Mouse {
    held: Vec<Button>,
    position: (u16, u16),
}

impl Mouse {
    pub fn move_to(&mut self, position: (u16, u16)) -> Option<FastPathInputEvent> {
        if std::mem::replace(&mut self.position, position) == position {
            return None;
        }
        Some(self.event(PointerFlags::MOVE, 0))
    }

    pub fn button(
        &mut self,
        button: Button,
        down: bool,
        position: (u16, u16),
    ) -> Option<FastPathInputEvent> {
        self.position = position;
        let known = self.held.iter().position(|held| *held == button);
        match (down, known) {
            (true, None) => self.held.push(button),
            (false, Some(index)) => {
                self.held.remove(index);
            }
            // The release of a press that went elsewhere, or a second press of a held button.
            _ => return None,
        }
        Some(self.button_event(button, down))
    }

    fn button_event(&self, button: Button, down: bool) -> FastPathInputEvent {
        let pressed = if down {
            PointerFlags::DOWN
        } else {
            PointerFlags::empty()
        };
        let extended = |which| {
            let pressed = if down {
                PointerXFlags::DOWN
            } else {
                PointerXFlags::empty()
            };
            FastPathInputEvent::MouseEventEx(MouseXPdu {
                flags: which | pressed,
                x_position: self.position.0,
                y_position: self.position.1,
            })
        };
        match button {
            Button::Left => self.event(PointerFlags::LEFT_BUTTON | pressed, 0),
            Button::Right => self.event(PointerFlags::RIGHT_BUTTON | pressed, 0),
            Button::Middle => self.event(PointerFlags::MIDDLE_BUTTON_OR_WHEEL | pressed, 0),
            Button::Back => extended(PointerXFlags::BUTTON1),
            Button::Forward => extended(PointerXFlags::BUTTON2),
        }
    }

    /// `delta` is in the unit of `WM_MOUSEWHEEL`. One event holds 9 bits, so a large turn needs more.
    pub fn wheel(&self, delta: i16, horizontal: bool) -> Vec<FastPathInputEvent> {
        let axis = if horizontal {
            PointerFlags::HORIZONTAL_WHEEL
        } else {
            PointerFlags::VERTICAL_WHEEL
        };
        let mut rest = i32::from(delta);
        let mut events = Vec::new();
        while rest != 0 {
            let part = rest.clamp(-255, 255);
            rest -= part;
            events.push(self.event(axis, part as i16));
        }
        events
    }

    pub fn is_dragging(&self) -> bool {
        !self.held.is_empty()
    }

    pub fn release_all(&mut self) -> Vec<FastPathInputEvent> {
        std::mem::take(&mut self.held)
            .into_iter()
            .map(|button| self.button_event(button, false))
            .collect()
    }

    fn event(&self, flags: PointerFlags, wheel: i16) -> FastPathInputEvent {
        FastPathInputEvent::MouseEvent(MousePdu {
            flags,
            number_of_wheel_rotation_units: wheel,
            x_position: self.position.0,
            y_position: self.position.1,
        })
    }
}

/// The UI never waits for protocol capacity. Only adjacent absolute motion can be replaced.
#[derive(Default)]
pub struct Outbox {
    waiting: Mutex<VecDeque<(Instant, FastPathInputEvent)>>,
    ready: Notify,
}

impl Outbox {
    pub fn push(&self, event: FastPathInputEvent) {
        let mut queue = self.waiting.lock().unwrap();
        let now = Instant::now();
        match queue.back_mut() {
            Some(last) if is_move(&event) && is_move(&last.1) => *last = (now, event),
            _ => queue.push_back((now, event)),
        }
        self.ready.notify_one();
    }

    pub fn clear(&self) {
        self.waiting.lock().unwrap().clear();
    }

    pub async fn run(self: Arc<Self>, sender: RdpInputSender, stats: Arc<Metrics>) {
        loop {
            self.ready.notified().await;
            while !self.waiting.lock().unwrap().is_empty() {
                let Some(permit) = sender.reserve_input().await else {
                    return;
                };
                let (created, events) = {
                    let mut queue = self.waiting.lock().unwrap();
                    stats.peak_depth.fetch_max(queue.len() as u64, Relaxed);
                    let Some((created, event)) = queue.pop_front() else {
                        continue;
                    };
                    let mut events = smallvec![event];
                    for _ in 1..8 {
                        let Some((_, next)) = queue.pop_front() else {
                            break;
                        };
                        events.push(next);
                    }
                    (created, events)
                };
                stats.input_count.fetch_add(events.len() as u64, Relaxed);
                // Keep at most one batch in the protocol queue. Newer pointer positions
                // can still replace stale moves in the outbox while decoding is busy.
                let (receipt, accepted) = tokio::sync::oneshot::channel();
                permit.send(RdpInputEvent::Interactive(events, receipt));
                let Ok(accepted) = accepted.await else { return };
                stats
                    .max_delay_us
                    .fetch_max(accepted.duration_since(created).as_micros() as u64, Relaxed);
            }
        }
    }
}

fn is_move(event: &FastPathInputEvent) -> bool {
    matches!(event, FastPathInputEvent::MouseEvent(event) if event.flags == PointerFlags::MOVE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(
        keyboard: &mut Keyboard,
        virtual_key: u16,
        scan_code: u8,
        extended: bool,
    ) -> KeyAction {
        keyboard.key(Key {
            virtual_key,
            scan_code,
            extended,
            up: false,
        })
    }

    fn release(
        keyboard: &mut Keyboard,
        virtual_key: u16,
        scan_code: u8,
        extended: bool,
    ) -> KeyAction {
        keyboard.key(Key {
            virtual_key,
            scan_code,
            extended,
            up: true,
        })
    }

    fn sent(keys: &[(KeyboardFlags, u8)]) -> KeyAction {
        KeyAction::Send(
            keys.iter()
                .map(|&(flags, code)| FastPathInputEvent::KeyboardEvent(flags, code))
                .collect(),
        )
    }

    #[test]
    fn repeats_are_sent_and_released_once() {
        let mut keyboard = Keyboard::default();
        for _ in 0..3 {
            assert_eq!(
                press(&mut keyboard, 0x41, 0x1E, false),
                sent(&[(DOWN, 0x1E)])
            );
        }
        assert_eq!(
            release(&mut keyboard, 0x41, 0x1E, false),
            sent(&[(RELEASE, 0x1E)])
        );
        assert_eq!(release(&mut keyboard, 0x41, 0x1E, false), sent(&[]));
    }

    #[test]
    fn losing_focus_releases_everything() {
        let mut keyboard = Keyboard::default();
        press(&mut keyboard, 0x11, CONTROL, true);
        press(&mut keyboard, 0x41, 0x1E, false);
        assert_eq!(
            KeyAction::Send(keyboard.release_all()),
            sent(&[(EXTENDED | RELEASE, CONTROL), (RELEASE, 0x1E)])
        );
        assert!(keyboard.release_all().is_empty());
    }

    #[test]
    fn control_alt_end_sends_control_alt_delete() {
        let mut keyboard = Keyboard::default();
        press(&mut keyboard, 0x11, CONTROL, false);
        press(&mut keyboard, 0x12, ALT, false);
        assert_eq!(
            press(&mut keyboard, 0x23, END, true),
            sent(&[(EXTENDED, DELETE)])
        );
        // The release must match even when Ctrl and Alt go up first.
        release(&mut keyboard, 0x11, CONTROL, false);
        release(&mut keyboard, 0x12, ALT, false);
        assert_eq!(
            release(&mut keyboard, 0x23, END, true),
            sent(&[(EXTENDED | RELEASE, DELETE)])
        );
        assert_eq!(
            press(&mut keyboard, 0x23, END, true),
            sent(&[(EXTENDED, END)])
        );
        assert_eq!(
            release(&mut keyboard, 0x23, END, true),
            sent(&[(EXTENDED | RELEASE, END)])
        );
        assert_eq!(ctrl_alt_delete().len(), 6);
    }

    #[test]
    fn control_alt_break_toggles_full_screen() {
        let mut keyboard = Keyboard::default();
        press(&mut keyboard, 0x11, CONTROL, false);
        press(&mut keyboard, 0x12, ALT, false);
        assert_eq!(
            press(&mut keyboard, VK_CANCEL, BREAK, true),
            KeyAction::ToggleFullScreen
        );
        assert_eq!(release(&mut keyboard, VK_CANCEL, BREAK, true), sent(&[]));
    }

    #[test]
    fn odd_keys_get_their_protocol_codes() {
        let mut keyboard = Keyboard::default();
        assert_eq!(
            press(&mut keyboard, VK_NUMLOCK, 0x45, true),
            sent(&[(DOWN, 0x45)])
        );
        assert_eq!(
            press(&mut keyboard, 0x10, RIGHT_SHIFT, true),
            sent(&[(DOWN, RIGHT_SHIFT)])
        );
        let first = KeyboardFlags::EXTENDED1;
        assert_eq!(
            press(&mut keyboard, VK_PAUSE, 0x45, false),
            sent(&[
                (first, CONTROL),
                (DOWN, 0x45),
                (first | RELEASE, CONTROL),
                (RELEASE, 0x45)
            ])
        );
        // Print Screen as window messages report it, and then as a keyboard hook does.
        let both = [(EXTENDED, PRINT_SCREEN), (EXTENDED | RELEASE, PRINT_SCREEN)];
        assert_eq!(release(&mut keyboard, VK_SNAPSHOT, 0x37, true), sent(&both));
        assert_eq!(press(&mut keyboard, VK_SNAPSHOT, 0x54, false), sent(&both));
        assert_eq!(release(&mut keyboard, VK_SNAPSHOT, 0x37, true), sent(&[]));
    }

    #[test]
    fn large_wheel_turns_are_split() {
        let turns = |delta| -> Vec<i16> {
            let events = Mouse::default().wheel(delta, false);
            events
                .iter()
                .map(|event| match event {
                    FastPathInputEvent::MouseEvent(event) => event.number_of_wheel_rotation_units,
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        assert_eq!(turns(120), [120]);
        assert_eq!(turns(-600), [-255, -255, -90]);
        assert!(turns(0).is_empty());
    }

    #[test]
    fn buttons_are_released_where_the_pointer_is() {
        let mut mouse = Mouse::default();
        assert!(mouse.button(Button::Left, false, (5, 5)).is_none());
        assert!(mouse.button(Button::Left, true, (5, 5)).is_some());
        assert!(mouse.is_dragging());
        assert!(mouse.move_to((6, 7)).is_some());
        assert!(mouse.move_to((6, 7)).is_none());
        let FastPathInputEvent::MouseEvent(event) = mouse.release_all().remove(0) else {
            panic!()
        };
        assert_eq!(
            (event.flags, event.x_position, event.y_position),
            (PointerFlags::LEFT_BUTTON, 6, 7)
        );
    }

    #[test]
    fn a_full_queue_keeps_keys_and_the_last_move() {
        let (sender, mut receiver) = RdpInputSender::channel(1);
        let outbox = Arc::new(Outbox::default());
        let mut mouse = Mouse::default();
        outbox.push(FastPathInputEvent::KeyboardEvent(DOWN, 1));
        outbox.push(mouse.move_to((1, 1)).unwrap());
        outbox.push(mouse.move_to((2, 2)).unwrap());
        outbox.push(FastPathInputEvent::KeyboardEvent(RELEASE, 1));
        let received = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                let stats = Arc::new(Metrics::default());
                let worker = tokio::spawn(outbox.run(sender, stats.clone()));
                let mut received = Vec::new();
                while received.len() < 3 {
                    let event =
                        tokio::time::timeout(std::time::Duration::from_secs(1), receiver.recv())
                            .await
                            .unwrap()
                            .unwrap();
                    let RdpInputEvent::Interactive(events, receipt) = event else {
                        panic!()
                    };
                    receipt.send(Instant::now()).unwrap();
                    assert_eq!(events.len(), 3);
                    received.extend(events);
                }
                worker.abort();
                assert_eq!(stats.input_count.load(Relaxed), 3);
                received
            });
        assert_eq!(received[0], FastPathInputEvent::KeyboardEvent(DOWN, 1));
        let FastPathInputEvent::MouseEvent(event) = &received[1] else {
            panic!()
        };
        assert_eq!((event.x_position, event.y_position), (2, 2));
        assert_eq!(received[2], FastPathInputEvent::KeyboardEvent(RELEASE, 1));
    }

    #[test]
    fn types_clipboard_text_with_enter_tab_and_unicode() {
        let events = type_text("ab\r\nc\td");
        assert_eq!(
            events,
            vec![
                FastPathInputEvent::UnicodeKeyboardEvent(DOWN, b'a' as u16),
                FastPathInputEvent::UnicodeKeyboardEvent(RELEASE, b'a' as u16),
                FastPathInputEvent::UnicodeKeyboardEvent(DOWN, b'b' as u16),
                FastPathInputEvent::UnicodeKeyboardEvent(RELEASE, b'b' as u16),
                FastPathInputEvent::KeyboardEvent(DOWN, ENTER),
                FastPathInputEvent::KeyboardEvent(RELEASE, ENTER),
                FastPathInputEvent::UnicodeKeyboardEvent(DOWN, b'c' as u16),
                FastPathInputEvent::UnicodeKeyboardEvent(RELEASE, b'c' as u16),
                FastPathInputEvent::KeyboardEvent(DOWN, TAB),
                FastPathInputEvent::KeyboardEvent(RELEASE, TAB),
                FastPathInputEvent::UnicodeKeyboardEvent(DOWN, b'd' as u16),
                FastPathInputEvent::UnicodeKeyboardEvent(RELEASE, b'd' as u16),
            ]
        );
    }
}

#[cfg(test)]
mod backlog_tests {
    use super::*;

    #[test]
    fn slow_decoder_coalesces_motion_without_losing_key_transitions() {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                let (sender, mut rx) = RdpInputSender::channel(128);
                let queue = Arc::new(Outbox::default());
                let worker = tokio::spawn(queue.clone().run(sender, Arc::new(Metrics::default())));
                let mut mouse = Mouse::default();
                queue.push(mouse.move_to((1, 1)).unwrap());
                let RdpInputEvent::Interactive(_, ack) = rx.recv().await.unwrap() else {
                    panic!()
                };
                for x in 2..=1000 {
                    queue.push(mouse.move_to((x, 1)).unwrap());
                    tokio::task::yield_now().await;
                }
                queue.push(FastPathInputEvent::KeyboardEvent(DOWN, 1));
                queue.push(mouse.move_to((1001, 1)).unwrap());
                queue.push(FastPathInputEvent::KeyboardEvent(RELEASE, 1));
                assert!(rx.is_empty());
                ack.send(Instant::now()).unwrap();
                let RdpInputEvent::Interactive(batch, _) = rx.recv().await.unwrap() else {
                    panic!()
                };
                assert_eq!(batch.len(), 4);
                assert!(
                    matches!(batch[0], FastPathInputEvent::MouseEvent(ref e) if e.x_position==1000)
                );
                assert_eq!(batch[1], FastPathInputEvent::KeyboardEvent(DOWN, 1));
                assert!(
                    matches!(batch[2], FastPathInputEvent::MouseEvent(ref e) if e.x_position==1001)
                );
                assert_eq!(batch[3], FastPathInputEvent::KeyboardEvent(RELEASE, 1));
                worker.abort();
            });
    }
}
