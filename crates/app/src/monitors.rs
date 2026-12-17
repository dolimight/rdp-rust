//! Monitor enumeration and multi-monitor layout builders for GCC and MS-RDPEDISP.

use ironrdp_displaycontrol::pdu::{
    DeviceScaleFactor, DisplayControlMonitorLayout, MonitorLayoutEntry,
};
use ironrdp_pdu::gcc::{ClientMonitorData, MONITOR_COUNT_MAX, Monitor, MonitorFlags};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::core::BOOL;

const MONITORINFOF_PRIMARY: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorInfo {
    pub rect: RECT,
    pub work: RECT,
    pub dpi: u32,
    pub primary: bool,
}

impl MonitorInfo {
    pub fn width(self) -> i32 {
        (self.rect.right - self.rect.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.rect.bottom - self.rect.top).max(0)
    }

    pub fn scale_percent(self) -> u32 {
        (self.dpi * 100 / 96).clamp(100, 500)
    }
}

/// Enumerates all active display monitors, with the primary monitor first.
pub fn enumerate() -> Vec<MonitorInfo> {
    let mut monitors: Vec<MonitorInfo> = Vec::new();
    // SAFETY: callback runs synchronously on this thread while `monitors` is alive.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(std::ptr::from_mut(&mut monitors) as isize),
        );
    }
    monitors.sort_by(|a, b| {
        b.primary
            .cmp(&a.primary)
            .then_with(|| a.rect.left.cmp(&b.rect.left))
            .then_with(|| a.rect.top.cmp(&b.rect.top))
    });
    monitors
}

unsafe extern "system" fn collect_monitor(
    handle: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: `data` points to the `Vec<MonitorInfo>` in `enumerate`.
    let monitors = unsafe { &mut *(data.0 as *mut Vec<MonitorInfo>) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` has `cbSize` set.
    if unsafe { GetMonitorInfoW(handle, &mut info) }.as_bool() {
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        // SAFETY: plain query on a live monitor handle.
        let _ = unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        monitors.push(MonitorInfo {
            rect: info.rcMonitor,
            work: info.rcWork,
            dpi: dpi_x.max(96),
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
    }
    BOOL(1)
}

/// Filters monitors by a `selectedmonitors` string (comma-separated 0-based indices).
/// Empty or invalid selections keep all monitors.
pub fn select(all: &[MonitorInfo], selected: &str) -> Vec<MonitorInfo> {
    let indices: Vec<usize> = selected
        .split(',')
        .filter_map(|part| part.trim().parse::<usize>().ok())
        .filter(|&index| index < all.len())
        .collect();
    let mut chosen: Vec<MonitorInfo> = if indices.is_empty() {
        all.to_vec()
    } else {
        let mut out = Vec::new();
        for index in indices {
            let monitor = all[index];
            if !out.contains(&monitor) {
                out.push(monitor);
            }
        }
        out
    };
    chosen.truncate(MONITOR_COUNT_MAX);
    // Ensure exactly one primary monitor is marked (prefer the system primary if included).
    if !chosen.is_empty() && !chosen.iter().any(|m| m.primary) {
        chosen[0].primary = true;
    }
    chosen
}

/// Smallest rectangle enclosing all monitors.
pub fn bounding_rect(monitors: &[MonitorInfo]) -> RECT {
    let Some(first) = monitors.first() else {
        return RECT::default();
    };
    monitors.iter().fold(first.rect, |acc, m| RECT {
        left: acc.left.min(m.rect.left),
        top: acc.top.min(m.rect.top),
        right: acc.right.max(m.rect.right),
        bottom: acc.bottom.max(m.rect.bottom),
    })
}

/// Primary monitor's rectangle, falling back to the first monitor.
pub fn primary_rect(monitors: &[MonitorInfo]) -> RECT {
    monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .map_or_else(RECT::default, |m| m.rect)
}

/// Builds the MS-RDPBCGR `ClientMonitorData` block with the primary monitor anchored at `(0, 0)`.
pub fn gcc_layout(monitors: &[MonitorInfo]) -> Option<ClientMonitorData> {
    if monitors.len() < 2 {
        return None;
    }
    let primary = monitors.iter().find(|m| m.primary).unwrap_or(&monitors[0]);
    let (origin_x, origin_y) = (primary.rect.left, primary.rect.top);
    let list: Vec<Monitor> = monitors
        .iter()
        .take(MONITOR_COUNT_MAX)
        .filter(|m| m.width() >= 200 && m.height() >= 200)
        .map(|m| {
            let left = m.rect.left - origin_x;
            let top = m.rect.top - origin_y;
            let width = (m.width().clamp(200, 8192)) & !1;
            let height = m.height().clamp(200, 8192);
            Monitor {
                left,
                top,
                right: left + width - 1,
                bottom: top + height - 1,
                flags: if m.primary {
                    MonitorFlags::PRIMARY
                } else {
                    MonitorFlags::empty()
                },
            }
        })
        .collect();
    (list.len() >= 2).then_some(ClientMonitorData { monitors: list })
}

/// Builds a `DisplayControlMonitorLayout` for dynamic multi-monitor updates (MS-RDPEDISP).
pub fn display_control_layout(monitors: &[MonitorInfo]) -> Option<DisplayControlMonitorLayout> {
    if monitors.len() < 2 {
        return None;
    }
    let primary = monitors.iter().find(|m| m.primary).unwrap_or(&monitors[0]);
    let (origin_x, origin_y) = (primary.rect.left, primary.rect.top);
    let mut entries = Vec::new();
    for m in monitors.iter().take(MONITOR_COUNT_MAX) {
        let width = (m.width().clamp(200, 8192) as u32) & !1;
        let height = m.height().clamp(200, 8192) as u32;
        let scale = m.scale_percent();
        let device_scale = match scale {
            180.. => DeviceScaleFactor::Scale180Percent,
            140.. => DeviceScaleFactor::Scale140Percent,
            _ => DeviceScaleFactor::Scale100Percent,
        };
        let entry = if m.primary {
            MonitorLayoutEntry::new_primary(width, height).ok()?
        } else {
            MonitorLayoutEntry::new_secondary(width, height)
                .ok()?
                .with_position(m.rect.left - origin_x, m.rect.top - origin_y)
                .ok()?
        };
        let entry = entry
            .with_desktop_scale_factor(scale)
            .ok()?
            .with_device_scale_factor(device_scale);
        entries.push(entry);
    }
    DisplayControlMonitorLayout::new(&entries).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(left: i32, top: i32, width: i32, height: i32, dpi: u32, primary: bool) -> MonitorInfo {
        let rect = RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        MonitorInfo {
            rect,
            work: rect,
            dpi,
            primary,
        }
    }

    #[test]
    fn normalizes_primary_to_origin_and_builds_layouts() {
        let monitors = vec![
            mon(1920, 0, 2560, 1440, 144, true),
            mon(0, 360, 1920, 1080, 96, false),
        ];
        let bounds = bounding_rect(&monitors);
        assert_eq!(
            (bounds.left, bounds.top, bounds.right, bounds.bottom),
            (0, 0, 4480, 1440)
        );

        let gcc = gcc_layout(&monitors).unwrap();
        assert_eq!(gcc.monitors.len(), 2);
        assert_eq!(
            (
                gcc.monitors[0].left,
                gcc.monitors[0].top,
                gcc.monitors[0].right,
                gcc.monitors[0].bottom
            ),
            (0, 0, 2559, 1439)
        );
        assert!(gcc.monitors[0].flags.contains(MonitorFlags::PRIMARY));
        assert_eq!(
            (
                gcc.monitors[1].left,
                gcc.monitors[1].top,
                gcc.monitors[1].right,
                gcc.monitors[1].bottom
            ),
            (-1920, 360, -1, 1439)
        );

        let disp = display_control_layout(&monitors).unwrap();
        assert_eq!(disp.monitors().len(), 2);
        assert!(disp.monitors()[0].is_primary());
        assert_eq!(disp.monitors()[1].position(), Some((-1920, 360)));
    }

    #[test]
    fn select_respects_indices_and_assigns_primary() {
        let all = vec![
            mon(0, 0, 1920, 1080, 96, true),
            mon(1920, 0, 1920, 1080, 96, false),
            mon(3840, 0, 1920, 1080, 96, false),
        ];
        let picked = select(&all, "1,2");
        assert_eq!(picked.len(), 2);
        assert!(picked[0].primary);
        assert!(!picked[1].primary);
        assert_eq!(select(&all, "").len(), 3);
    }

    #[test]
    fn single_monitor_returns_none_for_multimon_layouts() {
        let one = vec![mon(0, 0, 1920, 1080, 96, true)];
        assert!(gcc_layout(&one).is_none());
        assert!(display_control_layout(&one).is_none());
    }
}
