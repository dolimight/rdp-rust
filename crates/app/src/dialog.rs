//! Questions, messages and the sign-in prompt, in windows that look like the connection window.
//!
//! Each one is a small GPUI program on a thread of its own that ends with the answer. The caller
//! waits, but its windows keep working, and nothing of GPUI runs while no dialog is open.

use crate::motion::Reveal as _;
use std::os::windows::io::AsRawHandle as _;
use std::sync::mpsc::{Sender, channel};

use gpui::{
    App, AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, Styled as _, Subscription,
    Window, WindowBounds, WindowOptions, canvas, div, prelude::FluentBuilder as _, px, size,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ActiveTheme as _, Root, Sizable as _, h_flex, v_flex};
use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
use windows::Win32::Foundation::{HANDLE, HWND, RECT, WAIT_OBJECT_0};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GWLP_HWNDPARENT, GetClientRect, GetWindowRect, IsIconic, MB_ICONERROR, MB_OK,
    MSG, MWMO_INPUTAVAILABLE, MessageBoxW, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW,
    QS_ALLINPUT, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, TranslateMessage,
};
use windows::core::{PCWSTR, w};

use crate::launcher::{BUTTON_WIDTH, Icons, title};
use crate::win::{monitor_rects, scale, wide};

/// In pixels at 96 DPI. The height follows from the content.
const WIDTH: i32 = 460;
const HEADING_LINE: f32 = 26.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Information,
    Warning,
    Error,
    Shield,
    Key,
}

pub struct Prompt {
    pub icon: Icon,
    pub heading: String,
    pub text: String,
    /// Something to read letter by letter, such as a fingerprint, and what it is.
    pub code: Option<(&'static str, String)>,
    /// Names and what they mean.
    pub table: &'static [(&'static str, &'static str)],
    /// Asks for a login too, with this user name filled in.
    pub user: Option<String>,
    pub checkbox: Option<&'static str>,
    pub buttons: &'static [&'static str],
    /// Index into `buttons` of the one that Enter presses.
    pub default: usize,
}

impl Prompt {
    /// A message with a Close button.
    pub fn message(icon: Icon, heading: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            icon,
            heading: heading.into(),
            text: text.into(),
            code: None,
            table: &[],
            user: None,
            checkbox: None,
            buttons: &["Close"],
            default: 0,
        }
    }
}

/// Deliberately without `Debug`, because it can hold a password.
#[derive(Default)]
pub struct Answer {
    /// Index into the buttons, or `None` when the dialog was dismissed.
    pub button: Option<usize>,
    pub checked: bool,
    pub user: String,
    pub password: String,
}

impl Drop for Answer {
    fn drop(&mut self) {
        // SAFETY: zeroing UTF-8 bytes keeps valid UTF-8.
        unsafe { crate::credentials::wipe(self.password.as_bytes_mut()) };
        self.password.clear();
    }
}

/// Shows a dialog over `parent` and waits for the answer. Messages of this thread's windows are
/// handled meanwhile.
pub fn prompt(parent: Option<HWND>, prompt: Prompt) -> Answer {
    let message = format!("{}\n\n{}", prompt.heading, prompt.text);
    let (sender, answer) = channel();
    let (opened, is_open) = channel();
    let owner = Owner(parent.map(|window| window.0 as isize));
    owner.enable(false);
    let thread = std::thread::Builder::new()
        .name("dialog".into())
        .spawn(move || run(prompt, owner, sender, opened));
    if let Ok(thread) = &thread {
        wait(HANDLE(thread.as_raw_handle()));
    }
    owner.enable(true);
    if is_open.try_recv().is_err() {
        // Without a dialog nobody agreed to anything, but the message must not get lost.
        tracing::error!(message, "Unable to open a dialog");
        // SAFETY: the text outlives the call.
        unsafe {
            MessageBoxW(
                parent,
                PCWSTR(wide(&message).as_ptr()),
                w!("RDP Rust"),
                MB_OK | MB_ICONERROR,
            )
        };
    }
    answer.try_recv().unwrap_or_default()
}

pub fn show_error(parent: Option<HWND>, heading: &str, text: &str) {
    prompt(parent, Prompt::message(Icon::Error, heading, text));
}

/// The reasons of an error, in one line.
pub fn explain(error: &anyhow::Error) -> String {
    without_code(&format!("{error:#}")).to_owned()
}

/// Leaves out the number that the text of a Windows error ends with.
pub fn without_code(text: &str) -> &str {
    match text.rsplit_once(" (os error ") {
        Some((text, number)) if number.ends_with(')') => text,
        _ => text,
    }
}

/// Handles messages until the thread ends.
fn wait(thread: HANDLE) {
    let mut message = MSG::default();
    // SAFETY: an ordinary message loop; the caller keeps the handle open.
    unsafe {
        while MsgWaitForMultipleObjectsEx(
            Some(&[thread]),
            u32::MAX,
            QS_ALLINPUT,
            MWMO_INPUTAVAILABLE,
        ) != WAIT_OBJECT_0
        {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// The window a dialog belongs to, as a number that can go to another thread.
#[derive(Clone, Copy)]
struct Owner(Option<isize>);

impl Owner {
    fn window(self) -> Option<HWND> {
        self.0.map(|window| HWND(window as _))
    }

    fn enable(self, enabled: bool) {
        if let Some(window) = self.window() {
            // SAFETY: plain call, which fails for a window that is gone.
            let _ = unsafe { EnableWindow(window, enabled) };
        }
    }
}

fn run(prompt: Prompt, owner: Owner, sender: Sender<Answer>, opened: Sender<()>) {
    gpui_platform::application()
        .with_assets(Icons)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(WIDTH as f32), px(240.)),
                    cx,
                ))),
                // Shown once it has the height of its content.
                show: false,
                is_resizable: false,
                is_minimizable: false,
                ..title::window_options()
            };
            let window = cx.open_window(options, move |window, cx| {
                crate::theme::apply(Some(window), cx);
                let dialog = cx.new(|cx| Dialog::new(prompt, owner, sender, window, cx));
                cx.new(|cx| Root::new(dialog, window, cx))
            });
            cx.spawn(async move |cx| match window.await {
                Ok(_) => drop(opened.send(())),
                Err(error) => {
                    tracing::error!(%error, "Unable to open a dialog window");
                    let _ = cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            cx.activate(true);
        });
}

struct Dialog {
    prompt: Prompt,
    owner: Owner,
    sender: Sender<Answer>,
    checked: bool,
    /// The fields for the user name and the password.
    login: Option<(Entity<InputState>, Entity<InputState>)>,
    default: FocusHandle,
    /// The height the window has been given.
    height: Option<Pixels>,
    _subscriptions: Vec<Subscription>,
}

impl Dialog {
    fn new(
        prompt: Prompt,
        owner: Owner,
        sender: Sender<Answer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let default = cx.focus_handle();
        let mut subscriptions = Vec::new();
        let login = prompt.user.clone().map(|user| {
            let known = !user.is_empty();
            let name = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(r"DOMAIN\user")
                    .default_value(user)
            });
            let password = cx.new(|cx| InputState::new(window, cx).masked(true));
            for input in [&name, &password] {
                subscriptions.push(cx.subscribe_in(
                    input,
                    window,
                    |dialog: &mut Self, _, event, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            dialog.answer(dialog.prompt.default, window, cx);
                        }
                    },
                ));
            }
            let first = if known { &password } else { &name };
            first.update(cx, |input, cx| input.focus(window, cx));
            (name, password)
        });
        if login.is_none() {
            default.focus(window, cx);
        }
        // Closing the window is no answer, but the owner still has to come back.
        window.on_window_should_close(cx, move |_, _| {
            owner.enable(true);
            true
        });
        Self {
            prompt,
            owner,
            sender,
            checked: false,
            login,
            default,
            height: None,
            _subscriptions: subscriptions,
        }
    }

    fn answer(&mut self, button: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut answer = Answer {
            button: Some(button),
            checked: self.checked,
            user: String::new(),
            password: String::new(),
        };
        if let Some((user, password)) = self
            .login
            .as_ref()
            .filter(|_| button == self.prompt.default)
        {
            answer.user = user.read(cx).value().trim().to_owned();
            answer.password = password.read(cx).value().to_string();
            for (input, is_empty) in [
                (user, answer.user.is_empty()),
                (password, answer.password.is_empty()),
            ] {
                if is_empty {
                    return input.update(cx, |input, cx| input.focus(window, cx));
                }
            }
        }
        let _ = self.sender.send(answer);
        self.close(window);
    }

    fn close(&self, window: &mut Window) {
        // Windows activates the owner when its dialog goes away, but only if it can be used.
        self.owner.enable(true);
        window.remove_window();
    }

    /// Gives the window the height of its content, and shows it the first time.
    fn fit(&mut self, height: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        if self.height == Some(height) {
            return;
        }
        let first = self.height.replace(height).is_none();
        let Ok(RawWindowHandle::Win32(handle)) =
            window.window_handle().map(|handle| handle.as_raw())
        else {
            return;
        };
        let (handle, owner, height) = (
            handle.hwnd.get(),
            self.owner,
            f32::from(height).ceil() as i32,
        );
        // Windows calls back into GPUI here, which must be done with this frame by then.
        cx.spawn(async move |_, _| place(HWND(handle as _), owner.window(), height, first))
            .detach();
    }

    fn fields(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let (user, password) = self.login.as_ref()?;
        let label = |text: &'static str| {
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(text)
        };
        Some(
            v_flex()
                .gap_3()
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(label("User name"))
                        .child(Input::new(user)),
                )
                .child(
                    v_flex()
                        .gap_1p5()
                        .child(label("Password"))
                        .child(Input::new(password).mask_toggle()),
                ),
        )
    }

    fn icon(&self, cx: &App) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (icon, color) = match self.prompt.icon {
            Icon::Information => ("icons/info.svg", theme.muted_foreground),
            Icon::Warning => ("icons/triangle-alert.svg", theme.warning),
            Icon::Error => ("icons/circle-x.svg", theme.danger),
            Icon::Shield => ("icons/shield.svg", theme.muted_foreground),
            Icon::Key => ("icons/key-round.svg", theme.muted_foreground),
        };
        // As high as a line of the heading, so that the two are level.
        h_flex().h(px(HEADING_LINE)).flex_none().child(
            gpui_component::Icon::default()
                .path(icon)
                .large()
                .text_color(color),
        )
    }

    fn message(&self, cx: &App) -> impl IntoElement + use<> {
        let heading = div()
            .text_lg()
            .line_height(px(HEADING_LINE))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(self.prompt.heading.clone());
        let text = div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(self.prompt.text.clone());
        v_flex()
            .gap_1p5()
            .child(heading)
            .when(!self.prompt.text.is_empty(), |view| view.child(text))
    }

    fn code(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let (label, code) = self.prompt.code.clone()?;
        let theme = cx.theme();
        let label = div()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(label);
        let code = div()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(theme.muted)
            .font_family(theme.mono_font_family.clone())
            .text_sm()
            .child(code);
        Some(v_flex().gap_1p5().child(label).child(code))
    }

    fn table(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let muted = cx.theme().muted_foreground;
        let rows = self.prompt.table.iter().map(move |(name, meaning)| {
            h_flex()
                .items_start()
                .gap_3()
                .child(div().w(px(160.)).flex_none().child(*name))
                .child(div().flex_1().min_w_0().text_color(muted).child(*meaning))
        });
        (!self.prompt.table.is_empty()).then(|| v_flex().gap_1p5().text_sm().children(rows))
    }

    fn buttons(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let buttons: Vec<_> = self
            .prompt
            .buttons
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let button = Button::new(("button", index))
                    .label(*label)
                    .min_w(px(BUTTON_WIDTH))
                    .on_click(
                        cx.listener(move |dialog, _, window, cx| dialog.answer(index, window, cx)),
                    );
                match index == self.prompt.default {
                    true => button.primary().track_focus(&self.default),
                    false => button,
                }
            })
            .collect();
        h_flex().pt_2().gap_2().justify_end().children(buttons)
    }
}

impl Render for Dialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let checkbox = self.prompt.checkbox.map(|label| {
            Checkbox::new("checkbox")
                .label(label)
                .checked(self.checked)
                .on_change(cx.listener(|dialog, checked: &bool, _, cx| {
                    dialog.checked = *checked;
                    cx.notify();
                }))
        });
        // Everything is level with the heading. Only the icon is to the left of it.
        let content = v_flex()
            .flex_1()
            .min_w_0()
            .gap_4()
            .child(self.message(cx))
            .children(self.code(cx))
            .children(self.table(cx))
            .children(self.fields(cx))
            .children(checkbox);
        let body = v_flex()
            .p_5()
            .pt_3()
            .gap_4()
            .child(
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .flex_none()
                            .child(self.icon(cx))
                            .reveal("prompt-icon", 5., 155),
                    )
                    .child(content.reveal("prompt-body", 6., 180)),
            )
            .child(
                div()
                    .child(self.buttons(cx))
                    .reveal("prompt-actions", 5., 205),
            );
        let dialog = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, cx| {
                let _ = dialog.update(cx, |dialog, cx| dialog.fit(bounds.size.height, window, cx));
            },
            |_, _, _, _| {},
        );
        div()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_key_down(cx.listener(|dialog, event: &KeyDownEvent, window, _| {
                if event.keystroke.key == "escape" {
                    dialog.close(window);
                }
            }))
            .child(
                v_flex()
                    .relative()
                    .w_full()
                    .child(title::bar(false, window, cx))
                    .child(body)
                    .child(measure.absolute().size_full()),
            )
    }
}

/// Sizes a dialog for content of `height` and puts it in the middle of its owner, or of the screen.
fn place(window: HWND, owner: Option<HWND>, height: i32, first: bool) {
    // SAFETY: plain calls on windows that may be gone, which then fail.
    unsafe {
        if let Some(owner) = owner.filter(|_| first) {
            SetWindowLongPtrW(window, GWLP_HWNDPARENT, owner.0 as isize);
        }
        let reference = owner.filter(|owner| !IsIconic(*owner).as_bool());
        let (_, work) = monitor_rects(reference.unwrap_or(window));
        let mut around = work;
        if let Some(owner) = reference {
            let _ = GetWindowRect(owner, &mut around);
        }
        // Arriving on a screen with another DPI makes Windows change the size, so the second round
        // sets it for good.
        for _ in 0..2 {
            let (mut outer, mut inner) = (RECT::default(), RECT::default());
            let _ = GetWindowRect(window, &mut outer);
            let _ = GetClientRect(window, &mut inner);
            let dpi = GetDpiForWindow(reference.unwrap_or(window));
            let frame = (
                outer.right - outer.left - inner.right,
                outer.bottom - outer.top - inner.bottom,
            );
            let width = scale(WIDTH, dpi) + frame.0;
            let height = (scale(height, dpi) + frame.1).min(work.bottom - work.top);
            let left = (around.left + around.right - width) / 2;
            let top = ((around.top + around.bottom - height) / 2).max(work.top);
            let _ = SetWindowPos(
                window,
                None,
                left,
                top,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        if first {
            let _ = ShowWindow(window, SW_SHOW);
            let _ = SetForegroundWindow(window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_out_only_the_code() {
        assert_eq!(without_code("Refused. (os error 10061)"), "Refused.");
        assert_eq!(without_code("Refused."), "Refused.");
        assert_eq!(without_code("A (os error 5) B"), "A (os error 5) B");
    }
}
