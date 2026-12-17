//! Unified accent theme for both GPUI windows and Direct2D session chrome.
//!
//! Reads `%APPDATA%\rdp-rust[-dev]\theme.json` when present so users can pick a built-in preset
//! or define custom hex colors. Dev builds default to the Blue palette; Release builds default
//! to Rust Orange.

use std::path::{Path, PathBuf};

use gpui::{App, Hsla, Window, rgb};
use gpui_component::Theme;
use serde::{Deserialize, Serialize};

use crate::win;

pub const PRESETS: &[(&str, &str)] = &[
    ("auto", "Channel default"),
    ("blue", "Blue"),
    ("orange", "Rust Orange"),
    ("emerald", "Emerald"),
    ("violet", "Violet"),
    ("neutral", "Neutral"),
];

/// Persisted theme configuration in `%APPDATA%\rdp-rust[-dev]\theme.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeConfig {
    #[serde(default = "default_preset")]
    pub preset: String,
    /// Optional custom `#RRGGBB` overrides for future/user-authored custom themes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_hover: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_active: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_accent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_outer_top: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_outer_bottom: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_inner_top: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_inner_bottom: Option<String>,
}

fn default_preset() -> String {
    "auto".into()
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            preset: default_preset(),
            accent: None,
            accent_hover: None,
            accent_active: None,
            on_accent: None,
            logo_outer_top: None,
            logo_outer_bottom: None,
            logo_inner_top: None,
            logo_inner_bottom: None,
        }
    }
}

/// Resolved `0xRRGGBB` colors for a given light/dark mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_active: u32,
    pub on_accent: u32,
    pub ring: u32,
    pub progress: u32,
    pub badge_bg: u32,
    pub badge_fg: u32,
    pub logo_outer: (u32, u32),
    pub logo_inner: (u32, u32),
    /// When `false`, leave GPUI's default neutral primary button colors untouched.
    pub tint_primary: bool,
}

impl Palette {
    pub fn for_preset(preset: &str, dark: bool) -> Self {
        let effective = match preset {
            "auto" | "" => {
                if win::IS_DEV {
                    "blue"
                } else {
                    "orange"
                }
            }
            other => other,
        };
        match effective {
            "blue" => Self {
                accent: if dark { 0x38BDF8 } else { 0x0284C7 },
                accent_hover: if dark { 0x7DD3FC } else { 0x0369A1 },
                accent_active: if dark { 0x0EA5E9 } else { 0x075985 },
                on_accent: if dark { 0x0F172A } else { 0xFFFFFF },
                ring: if dark { 0x38BDF8 } else { 0x0284C7 },
                progress: if dark { 0x38BDF8 } else { 0x0284C7 },
                badge_bg: 0x38BDF8,
                badge_fg: 0x0F172A,
                logo_outer: (0x38BDF8, 0x0284C7),
                logo_inner: (0x1E293B, 0x0F172A),
                tint_primary: true,
            },
            "emerald" => Self {
                accent: if dark { 0x34D399 } else { 0x059669 },
                accent_hover: if dark { 0x6EE7B7 } else { 0x047857 },
                accent_active: if dark { 0x10B981 } else { 0x065F46 },
                on_accent: if dark { 0x052E16 } else { 0xFFFFFF },
                ring: if dark { 0x34D399 } else { 0x059669 },
                progress: if dark { 0x34D399 } else { 0x059669 },
                badge_bg: 0x34D399,
                badge_fg: 0x052E16,
                logo_outer: (0x34D399, 0x059669),
                logo_inner: (0x17312B, 0x0B1917),
                tint_primary: true,
            },
            "violet" => Self {
                accent: if dark { 0xA78BFA } else { 0x7C3AED },
                accent_hover: if dark { 0xC4B5FD } else { 0x6D28D9 },
                accent_active: if dark { 0x8B5CF6 } else { 0x5B21B6 },
                on_accent: if dark { 0x1E1033 } else { 0xFFFFFF },
                ring: if dark { 0xA78BFA } else { 0x7C3AED },
                progress: if dark { 0xA78BFA } else { 0x7C3AED },
                badge_bg: 0xA78BFA,
                badge_fg: 0x1E1033,
                logo_outer: (0xC084FC, 0x7C3AED),
                logo_inner: (0x2B2240, 0x151122),
                tint_primary: true,
            },
            "neutral" => Self {
                accent: if dark { 0xFAFAFA } else { 0x18181B },
                accent_hover: if dark { 0xE4E4E7 } else { 0x27272A },
                accent_active: if dark { 0xD4D4D8 } else { 0x3F3F46 },
                on_accent: if dark { 0x0A0A0A } else { 0xFAFAFA },
                ring: if dark { 0xA1A1AA } else { 0x71717A },
                progress: if dark { 0xE4E4E7 } else { 0x27272A },
                badge_bg: 0xA1A1AA,
                badge_fg: 0x0A0A0A,
                logo_outer: if win::IS_DEV {
                    (0x38BDF8, 0x0284C7)
                } else {
                    (0xFFAC49, 0xFF621B)
                },
                logo_inner: if win::IS_DEV {
                    (0x1E293B, 0x0F172A)
                } else {
                    (0x373C4B, 0x15171D)
                },
                tint_primary: false,
            },
            _ => Self {
                // Rust Orange
                accent: if dark { 0xFF7A33 } else { 0xEA580C },
                accent_hover: if dark { 0xFF9659 } else { 0xC2410C },
                accent_active: if dark { 0xFF621B } else { 0x9A3412 },
                on_accent: if dark { 0x090A0D } else { 0xFFFFFF },
                ring: if dark { 0xFF7A33 } else { 0xEA580C },
                progress: 0xEA7837,
                badge_bg: 0xFF621B,
                badge_fg: 0x090A0D,
                logo_outer: (0xFFAC49, 0xFF621B),
                logo_inner: (0x373C4B, 0x15171D),
                tint_primary: true,
            },
        }
    }

    pub fn resolve(config: &ThemeConfig, dark: bool) -> Self {
        let mut p = Self::for_preset(&config.preset, dark);
        if let Some(c) = config.accent.as_deref().and_then(parse_hex) {
            p.accent = c;
            p.ring = c;
            p.progress = c;
            p.badge_bg = c;
            p.tint_primary = true;
        }
        if let Some(c) = config.accent_hover.as_deref().and_then(parse_hex) {
            p.accent_hover = c;
        }
        if let Some(c) = config.accent_active.as_deref().and_then(parse_hex) {
            p.accent_active = c;
        }
        if let Some(c) = config.on_accent.as_deref().and_then(parse_hex) {
            p.on_accent = c;
            p.badge_fg = c;
        }
        if let Some(c) = config.logo_outer_top.as_deref().and_then(parse_hex) {
            p.logo_outer.0 = c;
        }
        if let Some(c) = config.logo_outer_bottom.as_deref().and_then(parse_hex) {
            p.logo_outer.1 = c;
        }
        if let Some(c) = config.logo_inner_top.as_deref().and_then(parse_hex) {
            p.logo_inner.0 = c;
        }
        if let Some(c) = config.logo_inner_bottom.as_deref().and_then(parse_hex) {
            p.logo_inner.1 = c;
        }
        p
    }
}

pub fn config_path() -> PathBuf {
    win::data_directory().join("theme.json")
}

pub fn load_config_from(path: &Path) -> ThemeConfig {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn load_config() -> ThemeConfig {
    load_config_from(&config_path())
}

pub fn save_config_to(path: &Path, config: &ThemeConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(config)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)
}

pub fn save_config(config: &ThemeConfig) -> std::io::Result<()> {
    save_config_to(&config_path(), config)
}

pub fn current(dark: bool) -> Palette {
    Palette::resolve(&load_config(), dark)
}

/// Syncs GPUI with Windows light/dark appearance and applies the active accent palette.
pub fn apply(window: Option<&mut Window>, cx: &mut App) {
    Theme::sync_system_appearance(window, cx);
    let dark = Theme::global(cx).mode.is_dark();
    let palette = current(dark);
    if !palette.tint_primary {
        return;
    }
    let primary: Hsla = rgb(palette.accent).into();
    let primary_hover: Hsla = rgb(palette.accent_hover).into();
    let primary_active: Hsla = rgb(palette.accent_active).into();
    let primary_fg: Hsla = rgb(palette.on_accent).into();
    let ring: Hsla = rgb(palette.ring).into();
    let progress: Hsla = rgb(palette.progress).into();

    let colors = &mut Theme::global_mut(cx).colors;
    colors.primary = primary;
    colors.primary_hover = primary_hover;
    colors.primary_active = primary_active;
    colors.primary_foreground = primary_fg;
    colors.button_primary = primary;
    colors.button_primary_hover = primary_hover;
    colors.button_primary_active = primary_active;
    colors.button_primary_foreground = primary_fg;
    colors.ring = ring;
    colors.caret = primary;
    colors.progress_bar = progress;
    colors.slider_bar = primary;
    colors.link = primary;
    colors.link_hover = primary_hover;
    colors.link_active = primary_active;
    colors.list_highlight_foreground = primary;
}

fn parse_hex(text: &str) -> Option<u32> {
    let hex = text.trim().strip_prefix('#').unwrap_or(text.trim());
    (hex.len() == 6)
        .then(|| u32::from_str_radix(hex, 16).ok())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_preset_uses_blue_in_dev_and_custom_overrides_work() {
        let auto = Palette::for_preset("auto", true);
        if win::IS_DEV {
            assert_eq!(auto.accent, 0x38BDF8);
            assert_eq!(auto.progress, 0x38BDF8);
        } else {
            assert_eq!(auto.accent, 0xFF7A33);
        }

        let custom = ThemeConfig {
            preset: "blue".into(),
            accent: Some("#112233".into()),
            on_accent: Some("FFFFFF".into()),
            ..Default::default()
        };
        let resolved = Palette::resolve(&custom, true);
        assert_eq!(resolved.accent, 0x112233);
        assert_eq!(resolved.progress, 0x112233);
        assert_eq!(resolved.on_accent, 0xFFFFFF);
    }

    #[test]
    fn theme_config_roundtrips_json() {
        let dir = std::env::temp_dir().join(format!("rdp-rust-theme-{}", std::process::id()));
        let path = dir.join("theme.json");
        let cfg = ThemeConfig {
            preset: "emerald".into(),
            ..Default::default()
        };
        save_config_to(&path, &cfg).unwrap();
        assert_eq!(load_config_from(&path), cfg);
        let _ = std::fs::remove_dir_all(dir);
    }
}
