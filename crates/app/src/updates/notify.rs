//! Native Windows 10/11 WinRT Toast notifications for background and in-app update alerts.
//!
//! Registers a per-user `HKCU\Software\Classes\AppUserModelId\<AUMID>` entry with the app's name
//! and PNG icon so unpackaged Win32 builds reliably display real Windows toast banners and appear
//! cleanly in Windows Settings -> System -> Notifications.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt as _;
use std::path::PathBuf;
use std::sync::OnceLock;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegSetValueExW,
};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::core::{HSTRING, IInspectable, PCWSTR};

use crate::win;

pub const AUMID: &str = if win::IS_DEV {
    "RDPRust.Dev"
} else {
    "RDPRust.App"
};

#[cfg(feature = "dev")]
const ICON_PNG: &[u8] = include_bytes!("../../../../assets/rdp-rust-dev.png");
#[cfg(not(feature = "dev"))]
const ICON_PNG: &[u8] = include_bytes!("../../../../assets/rdp-rust.png");

/// Registers the app's AUMID in `HKCU\Software\Classes\AppUserModelId` and binds the current
/// process to it so Windows 10/11 delivers real toast banners with the app's name and icon.
pub fn ensure_registered() {
    static REGISTERED: OnceLock<()> = OnceLock::new();
    REGISTERED.get_or_init(|| {
        let icon_path = write_toast_icon();
        register_aumid_registry(icon_path.as_deref());
        let aumid = HSTRING::from(AUMID);
        // SAFETY: valid null-terminated UTF-16 string.
        let _ = unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR(aumid.as_ptr())) };
    });
}

fn write_toast_icon() -> Option<PathBuf> {
    let path = super::dir().join("app-icon.png");
    let up_to_date = std::fs::metadata(&path)
        .map(|meta| meta.len() == ICON_PNG.len() as u64)
        .unwrap_or(false);
    if !up_to_date && let Err(error) = std::fs::write(&path, ICON_PNG) {
        tracing::debug!(%error, "Unable to write toast notification icon");
        return None;
    }
    Some(path)
}

fn register_aumid_registry(icon_path: Option<&std::path::Path>) {
    let subkey = wide_null(&format!("Software\\Classes\\AppUserModelId\\{AUMID}"));
    // SAFETY: standard per-user HKCU registry creation and cleanup.
    unsafe {
        let mut key = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        )
        .is_err()
        {
            return;
        }
        set_reg_sz(key, "DisplayName", win::APP_NAME);
        set_reg_sz(key, "IconBackgroundColor", "FF09090B");
        if let Some(path) = icon_path {
            set_reg_sz(key, "IconUri", &path.to_string_lossy());
        }
        set_reg_dword(key, "ShowInSettings", 1);
        let _ = RegCloseKey(key);
    }
}

unsafe fn set_reg_sz(key: HKEY, name: &str, value: &str) {
    let name = wide_null(name);
    let value = wide_null(value);
    // SAFETY: `value` is a live UTF-16 slice; byte length matches `value.len() * 2`.
    let bytes = unsafe { std::slice::from_raw_parts(value.as_ptr().cast::<u8>(), value.len() * 2) };
    // SAFETY: valid open registry key handle.
    let _ = unsafe { RegSetValueExW(key, PCWSTR(name.as_ptr()), Some(0), REG_SZ, Some(bytes)) };
}

unsafe fn set_reg_dword(key: HKEY, name: &str, value: u32) {
    let name = wide_null(name);
    let bytes = value.to_le_bytes();
    // SAFETY: valid open registry key handle.
    let _ = unsafe { RegSetValueExW(key, PCWSTR(name.as_ptr()), Some(0), REG_DWORD, Some(&bytes)) };
}

fn wide_null(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Builds a `ToastGeneric` XML payload with properly escaped text and an optional action button.
pub fn build_toast_xml(title: &str, body: &str, action_label: Option<&str>) -> String {
    let title = xml_escape(title);
    let body = xml_escape(body);
    let actions = match action_label {
        Some(label) => {
            let label = xml_escape(label);
            format!(
                r#"<actions><action content="{label}" arguments="open-updates" activationType="foreground"/></actions>"#
            )
        }
        None => String::new(),
    };
    format!(
        r#"<toast launch="open-updates"><visual><binding template="ToastGeneric"><text>{title}</text><text>{body}</text></binding></visual>{actions}</toast>"#
    )
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Shows a native Windows 10/11 toast notification. Keep the returned `ToastNotification` alive
/// while waiting for `on_activate` clicks.
pub fn show_toast(
    title: &str,
    body: &str,
    action_label: Option<&str>,
    on_activate: Option<Box<dyn Fn() + Send + Sync + 'static>>,
) -> windows::core::Result<ToastNotification> {
    ensure_registered();
    let xml = build_toast_xml(title, body, action_label);
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    if let Some(callback) = on_activate {
        let handler = TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
            callback();
            Ok(())
        });
        let _ = toast.Activated(&handler);
    }
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?;
    notifier.Show(&toast)?;
    Ok(toast)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_escaped_toast_xml_with_optional_action() {
        let xml = build_toast_xml(
            "RDP Rust <0.2.6> & Ready",
            "Click \"Open\" to install 'now'.",
            Some("Open Updates"),
        );
        assert!(xml.contains("RDP Rust &lt;0.2.6&gt; &amp; Ready"));
        assert!(xml.contains("Click &quot;Open&quot; to install &apos;now&apos;."));
        assert!(xml.contains(r#"<action content="Open Updates""#));

        let plain = build_toast_xml("Up to date", "No updates", None);
        assert!(!plain.contains("<actions>"));
    }
}
