//! Captures the remote desktop framebuffer to the Windows clipboard and Pictures folder.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, ensure};
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_DIB;

/// Builds a bottom-up 32-bpp Windows DIB (BITMAPINFOHEADER + BGRA pixel data) from `0x00RRGGBB`
/// top-down pixels.
pub fn encode_dib(width: u16, height: u16, pixels: &[u32]) -> anyhow::Result<Vec<u8>> {
    let (w, h) = (usize::from(width), usize::from(height));
    ensure!(
        w > 0 && h > 0 && pixels.len() >= w * h,
        "Empty remote desktop"
    );
    let header_size = size_of::<BITMAPINFOHEADER>();
    let image_bytes = w * h * 4;
    let header = BITMAPINFOHEADER {
        biSize: header_size as u32,
        biWidth: i32::from(width),
        biHeight: i32::from(height), // positive = bottom-up DIB (universal for CF_DIB)
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: image_bytes as u32,
        ..Default::default()
    };
    let mut out = Vec::with_capacity(header_size + image_bytes);
    // SAFETY: `BITMAPINFOHEADER` is plain-old-data with no padding invariants violated on read.
    let header_bytes = unsafe {
        std::slice::from_raw_parts(std::ptr::from_ref(&header).cast::<u8>(), header_size)
    };
    out.extend_from_slice(header_bytes);
    for y in (0..h).rev() {
        let row = &pixels[y * w..(y + 1) * w];
        for &px in row {
            out.extend_from_slice(&[
                (px & 0xFF) as u8,
                ((px >> 8) & 0xFF) as u8,
                ((px >> 16) & 0xFF) as u8,
                0xFF,
            ]);
        }
    }
    Ok(out)
}

/// Builds a complete `.bmp` file (14-byte file header + DIB).
pub fn encode_bmp(width: u16, height: u16, pixels: &[u32]) -> anyhow::Result<Vec<u8>> {
    let dib = encode_dib(width, height, pixels)?;
    let offset = (14 + size_of::<BITMAPINFOHEADER>()) as u32;
    let file_size = (14 + dib.len()) as u32;
    let mut bmp = Vec::with_capacity(file_size as usize);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&offset.to_le_bytes());
    bmp.extend_from_slice(&dib);
    Ok(bmp)
}

/// Downscales a top-down `0x00RRGGBB` framebuffer to fit within `(max_w, max_h)` while
/// preserving aspect ratio, and encodes it as a `.bmp` thumbnail for Home Screen cards.
pub fn encode_thumbnail_bmp(
    width: u16,
    height: u16,
    pixels: &[u32],
    max_w: u16,
    max_h: u16,
) -> anyhow::Result<Vec<u8>> {
    let (sw, sh) = (usize::from(width), usize::from(height));
    ensure!(
        sw > 0 && sh > 0 && pixels.len() >= sw * sh,
        "Empty remote desktop"
    );
    ensure!(max_w > 0 && max_h > 0, "Invalid thumbnail size");

    let scale_w = f64::from(max_w) / sw as f64;
    let scale_h = f64::from(max_h) / sh as f64;
    let scale = scale_w.min(scale_h).min(1.0);
    let tw = ((sw as f64 * scale).round() as usize).clamp(1, usize::from(max_w));
    let th = ((sh as f64 * scale).round() as usize).clamp(1, usize::from(max_h));

    let mut scaled = vec![0u32; tw * th];
    for ty in 0..th {
        let y0 = (ty * sh) / th;
        let y1 = (((ty + 1) * sh) / th).max(y0 + 1).min(sh);
        for tx in 0..tw {
            let x0 = (tx * sw) / tw;
            let x1 = (((tx + 1) * sw) / tw).max(x0 + 1).min(sw);
            let mut r = 0u64;
            let mut g = 0u64;
            let mut b = 0u64;
            let mut count = 0u64;
            for sy in y0..y1 {
                let row = &pixels[sy * sw..sy * sw + sw];
                for &px in &row[x0..x1] {
                    r += u64::from((px >> 16) & 0xFF);
                    g += u64::from((px >> 8) & 0xFF);
                    b += u64::from(px & 0xFF);
                    count += 1;
                }
            }
            let count = count.max(1);
            scaled[ty * tw + tx] =
                (((r / count) as u32) << 16) | (((g / count) as u32) << 8) | ((b / count) as u32);
        }
    }
    encode_bmp(tw as u16, th as u16, &scaled)
}

/// Copies the remote desktop snapshot to the Windows clipboard as `CF_DIB`.
pub fn copy_to_clipboard(
    window: HWND,
    width: u16,
    height: u16,
    pixels: &[u32],
) -> anyhow::Result<()> {
    let dib = encode_dib(width, height, pixels)?;
    // SAFETY: standard Win32 clipboard ownership protocol; memory is freed by Windows after
    // `SetClipboardData` succeeds.
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, dib.len()).context("GlobalAlloc failed")?;
        let ptr = GlobalLock(handle);
        ensure!(!ptr.is_null(), "GlobalLock returned null");
        std::ptr::copy_nonoverlapping(dib.as_ptr(), ptr.cast::<u8>(), dib.len());
        let _ = GlobalUnlock(handle);

        OpenClipboard(Some(window)).context("Unable to open the clipboard")?;
        let result = (|| -> anyhow::Result<()> {
            EmptyClipboard().context("Unable to clear the clipboard")?;
            SetClipboardData(u32::from(CF_DIB.0), Some(HANDLE(handle.0)))
                .context("Unable to place the screenshot on the clipboard")?;
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

/// Saves a `.bmp` screenshot into `%USERPROFILE%\Pictures\RDP Rust\`.
pub fn save_to_pictures(
    host: &str,
    width: u16,
    height: u16,
    pixels: &[u32],
) -> anyhow::Result<PathBuf> {
    let bmp = encode_bmp(width, height, pixels)?;
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let folder = base.join("Pictures").join(crate::win::APP_NAME);
    std::fs::create_dir_all(&folder)?;
    let safe_host: String = host
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let path = folder.join(format!("{safe_host}-{stamp}.bmp"));
    std::fs::write(&path, bmp)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_valid_dib_and_bmp_headers() {
        // 2x2 top-down image: top-left red, bottom-right blue
        let pixels = [0x00FF0000, 0x0000FF00, 0x00FFFF00, 0x000000FF];
        let bmp = encode_bmp(2, 2, &pixels).unwrap();
        assert_eq!(&bmp[0..2], b"BM");
        let file_size = u32::from_le_bytes(bmp[2..6].try_into().unwrap()) as usize;
        assert_eq!(file_size, bmp.len());
        // Bottom row comes first in bottom-up DIB: pixel (0,1) = 0x00FFFF00 -> B=0, G=255, R=255
        let pixel_start = 14 + size_of::<BITMAPINFOHEADER>();
        assert_eq!(
            &bmp[pixel_start..pixel_start + 4],
            &[0x00, 0xFF, 0xFF, 0xFF]
        );
        assert_eq!(
            &bmp[pixel_start + 4..pixel_start + 8],
            &[0xFF, 0x00, 0x00, 0xFF]
        );
    }

    #[test]
    fn encodes_downscaled_thumbnail_bmp() {
        let pixels = vec![0x0038BDF8u32; 640 * 360];
        let bmp = encode_thumbnail_bmp(640, 360, &pixels, 320, 180).unwrap();
        assert_eq!(&bmp[0..2], b"BM");
        let w = i32::from_le_bytes(bmp[18..22].try_into().unwrap());
        let h = i32::from_le_bytes(bmp[22..26].try_into().unwrap());
        assert_eq!((w, h), (320, 180));
    }
}
