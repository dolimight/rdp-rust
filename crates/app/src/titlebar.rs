//! Native session chrome and shared dimensions for the GPUI connection and prompt windows.
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};

pub const HEIGHT: i32 = 36;
pub const BUTTON: i32 = 46;
pub const LOGO: f32 = 18.0;
pub const LOGO_LEFT: f32 = 18.0;
pub const TITLE_LEFT: f32 = LOGO_LEFT + LOGO + 8.0;
pub const TITLE_SIZE: f32 = 13.0;
pub const GLYPH_SIZE: f32 = 10.0;

/// Leave hit testing, caption glyphs and Snap Layouts to Windows.
pub fn apply_theme(window: HWND) {
    let dark = i32::from(crate::paint::is_dark());
    // SAFETY: DWM copies the BOOL during this call. Older systems use the default caption.
    unsafe {
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            std::ptr::from_ref(&dark).cast(),
            size_of::<i32>() as u32,
        );
    }
}
