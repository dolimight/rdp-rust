//! Local drive enumeration and `drivestoredirect` parsing/formatting for the launcher UI.

use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::core::PCWSTR;

use crate::win::{from_wide, wide};

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;
const DRIVE_RAMDISK: u32 = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveInfo {
    pub letter: char,
    pub label: String,
    pub kind: &'static str,
}

impl DriveInfo {
    pub fn display_name(&self) -> String {
        if self.label.is_empty() {
            format!("{}:\\ ({})", self.letter, self.kind)
        } else {
            format!("{}:\\ {} ({})", self.letter, self.label, self.kind)
        }
    }
}

/// Lists mounted Windows logical drives (fixed, removable, network, optical, RAM).
pub fn list_drives() -> Vec<DriveInfo> {
    // SAFETY: plain system query returning a bitmask for A..Z.
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for bit in 0..26u32 {
        if (mask & (1 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit as u8) as char;
        let root = wide(&format!("{letter}:\\"));
        // SAFETY: `root` is null-terminated UTF-16.
        let kind_code = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
        let kind = match kind_code {
            DRIVE_FIXED => "Local Disk",
            DRIVE_REMOVABLE => "Removable",
            DRIVE_REMOTE => "Network",
            DRIVE_CDROM => "Optical",
            DRIVE_RAMDISK => "RAM Disk",
            _ => continue,
        };
        let mut volume = [0u16; 128];
        // SAFETY: `root` and `volume` outlive the call; optional out-pointers are null.
        let ok = unsafe {
            GetVolumeInformationW(
                PCWSTR(root.as_ptr()),
                Some(&mut volume),
                None,
                None,
                None,
                None,
            )
            .is_ok()
        };
        let label = if ok {
            from_wide(&volume)
        } else {
            String::new()
        };
        drives.push(DriveInfo {
            letter,
            label,
            kind,
        });
    }
    drives
}

/// Structured view of an `.rdp` `drivestoredirect` string.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriveSelection {
    pub all: bool,
    pub dynamic: bool,
    pub letters: Vec<char>,
}

impl DriveSelection {
    pub fn parse(spec: &str) -> Self {
        let mut sel = Self::default();
        for token in spec.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            if token == "*" {
                sel.all = true;
            } else if token.eq_ignore_ascii_case("DynamicDrives") {
                sel.dynamic = true;
            } else if let Some(first) = token.chars().next()
                && first.is_ascii_alphabetic()
                && token.as_bytes().get(1) == Some(&b':')
            {
                let upper = first.to_ascii_uppercase();
                if !sel.letters.contains(&upper) {
                    sel.letters.push(upper);
                }
            }
        }
        sel.letters.sort_unstable();
        sel
    }

    pub fn to_rdp_value(&self) -> String {
        if self.all {
            return if self.dynamic {
                "*;DynamicDrives;".into()
            } else {
                "*".into()
            };
        }
        let mut parts: Vec<String> = self
            .letters
            .iter()
            .map(|letter| format!("{letter}:\\"))
            .collect();
        if self.dynamic {
            parts.push("DynamicDrives".into());
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("{};", parts.join(";"))
        }
    }

    pub fn toggle_letter(&mut self, letter: char, enabled: bool) {
        let upper = letter.to_ascii_uppercase();
        if enabled {
            if !self.letters.contains(&upper) {
                self.letters.push(upper);
                self.letters.sort_unstable();
            }
        } else {
            self.all = false;
            self.letters.retain(|&c| c != upper);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_roundtrips_drive_selection() {
        let mut sel = DriveSelection::parse(r"d:\;C:;DynamicDrives;");
        assert!(!sel.all);
        assert!(sel.dynamic);
        assert_eq!(sel.letters, vec!['C', 'D']);
        assert_eq!(sel.to_rdp_value(), r"C:\;D:\;DynamicDrives;");

        sel.toggle_letter('C', false);
        assert_eq!(sel.to_rdp_value(), r"D:\;DynamicDrives;");

        let all = DriveSelection::parse("*");
        assert!(all.all);
        assert_eq!(all.to_rdp_value(), "*");
    }
}
