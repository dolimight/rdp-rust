//! Turns remote pointer images into Windows cursors.

use ironrdp_graphics::pointer::DecodedPointer;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HCURSOR, ICONINFO};

/// The caller destroys the cursor.
pub fn create(pointer: &DecodedPointer) -> windows::core::Result<HCURSOR> {
    let (width, height) = (usize::from(pointer.width), usize::from(pointer.height));
    if width == 0 || height == 0 || pointer.bitmap_data.len() != width * height * 4 {
        return Err(E_INVALIDARG.into());
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: i32::from(pointer.width),
            // Negative: the first row is the top one.
            biHeight: -i32::from(pointer.height),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // The mask is not used for images with alpha, but it has to exist. Its rows are 16-bit aligned.
    let mask = vec![0xFFu8; width.div_ceil(16) * 2 * height];
    let mut pixels = std::ptr::null_mut();
    // SAFETY: the section holds `width * height` pixels of 4 bytes, the size checked above. The
    // bitmaps are copied into the cursor and deleted here.
    unsafe {
        let color = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut pixels, None, 0)?;
        let target = std::slice::from_raw_parts_mut(pixels.cast::<u8>(), pointer.bitmap_data.len());
        for (target, source) in target
            .chunks_exact_mut(4)
            .zip(pointer.bitmap_data.chunks_exact(4))
        {
            target.copy_from_slice(&[source[2], source[1], source[0], source[3]]);
        }
        let mask = CreateBitmap(
            i32::from(pointer.width),
            i32::from(pointer.height),
            1,
            1,
            Some(mask.as_ptr().cast()),
        );
        let cursor = CreateIconIndirect(&ICONINFO {
            fIcon: false.into(),
            xHotspot: pointer.hotspot_x.into(),
            yHotspot: pointer.hotspot_y.into(),
            hbmMask: mask,
            hbmColor: color,
        });
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mask.into());
        Ok(HCURSOR(cursor?.0))
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::DestroyCursor;

    use super::*;

    #[test]
    fn creates_cursors_and_rejects_damaged_ones() {
        let mut pointer = DecodedPointer {
            width: 33,
            height: 20,
            hotspot_x: 3,
            hotspot_y: 4,
            bitmap_data: vec![0x80; 33 * 20 * 4],
        };
        // SAFETY: the cursor was just made.
        unsafe { DestroyCursor(create(&pointer).unwrap()).unwrap() };
        pointer.bitmap_data.pop();
        assert!(create(&pointer).is_err());
    }
}
