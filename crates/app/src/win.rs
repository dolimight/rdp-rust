//! Small wrappers over the Win32 calls that more than one module needs.

use std::path::PathBuf;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, GWLP_USERDATA, GetWindowLongPtrW, HCURSOR, HICON, ICON_BIG,
    IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, RegisterClassExW, SendMessageW, SetWindowLongPtrW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_SETICON, WNDCLASSEXW,
};
use windows::core::PCWSTR;

/// A string with the terminating zero Windows wants.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The text before the first zero.
pub fn from_wide(text: &[u16]) -> String {
    String::from_utf16_lossy(text.split(|&unit| unit == 0).next().unwrap_or_default())
}

pub fn instance() -> HINSTANCE {
    // SAFETY: no name asks for this executable's own module, which is always loaded.
    unsafe { GetModuleHandleW(None) }
        .expect("own module")
        .into()
}

/// Scales a length given for 96 DPI.
pub fn scale(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}

/// The rectangles of the monitor a window is on: all of it, and without the taskbar.
pub fn monitor_rects(window: HWND) -> (RECT, RECT) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` declares its size.
    unsafe {
        let _ = GetMonitorInfoW(
            MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
            &mut info,
        );
    }
    (info.rcMonitor, info.rcWork)
}

pub type WindowProcedure = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

pub struct Class<'a> {
    pub name: PCWSTR,
    pub procedure: WindowProcedure,
    pub icon: HICON,
    pub cursor: HCURSOR,
    pub background: windows::Win32::Graphics::Gdi::HBRUSH,
    pub title: &'a str,
    pub style: WINDOW_STYLE,
    pub ex_style: WINDOW_EX_STYLE,
    pub parent: Option<HWND>,
}

/// Registers the class, which is harmless when it exists already, and creates a window of it.
pub fn create_window(class: Class<'_>) -> windows::core::Result<HWND> {
    let description = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(class.procedure),
        hInstance: instance(),
        hIcon: class.icon,
        hCursor: class.cursor,
        hbrBackground: class.background,
        lpszClassName: class.name,
        ..Default::default()
    };
    let title = wide(class.title);
    // SAFETY: the strings outlive the calls.
    unsafe {
        RegisterClassExW(&description);
        CreateWindowExW(
            class.ex_style,
            class.name,
            PCWSTR(title.as_ptr()),
            class.style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            class.parent,
            None,
            Some(instance()),
            None,
        )
    }
}

/// Gives the window the icon in the size the taskbar shows. Windows would shrink a larger one, which
/// makes it blurry.
pub fn set_taskbar_icon(window: HWND) {
    // SAFETY: loads this program's icon; the window keeps it until the program ends.
    unsafe {
        let size = scale(24, GetDpiForWindow(window));
        let name = PCWSTR(1 as _);
        match LoadImageW(
            Some(instance()),
            name,
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        ) {
            Ok(icon) => {
                let (kind, icon) = (WPARAM(ICON_BIG as usize), LPARAM(icon.0 as isize));
                SendMessageW(window, WM_SETICON, Some(kind), Some(icon));
            }
            Err(error) => tracing::warn!(%error, "Unable to load the icon"),
        }
    }
}

/// Attaches the state a window procedure works on. The caller keeps it alive until [`detach`].
pub fn attach<T>(window: HWND, state: &T) {
    // SAFETY: storing a pointer has no preconditions; `attached` documents its use.
    unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, std::ptr::from_ref(state) as isize) };
}

pub fn detach(window: HWND) {
    // SAFETY: as in `attach`.
    unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) };
}

/// The state given to [`attach`].
///
/// # Safety
///
/// `T` must be the type that was attached, and the state must still be alive.
pub unsafe fn attached<'a, T>(window: HWND) -> Option<&'a T> {
    // SAFETY: the caller vouches for the type and the lifetime.
    unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *const T).as_ref() }
}

/// `%APPDATA%\rdp-rust`, created when missing.
pub fn data_directory() -> PathBuf {
    directory("APPDATA")
}

/// `%LOCALAPPDATA%\rdp-rust`, created when missing.
pub fn local_directory() -> PathBuf {
    directory("LOCALAPPDATA")
}

fn directory(variable: &str) -> PathBuf {
    let path = PathBuf::from(std::env::var_os(variable).unwrap_or_default()).join("rdp-rust");
    if let Err(error) = std::fs::create_dir_all(&path) {
        tracing::warn!(%error, path = %path.display(), "Unable to create a settings folder");
    }
    path
}
