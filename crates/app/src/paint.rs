//! Flat drawing for the title bar, the connection bar and the status panel, with Direct2D.
//!
//! Everything is drawn into a bitmap in memory, which a window then shows. All lengths are in
//! pixels at 96 DPI.

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1DCRenderTarget,
    ID2D1Factory, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteInlineObject, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BitBlt,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SRCCOPY, SelectObject,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{Result, w};
use windows_numerics::Vector2;

/// `0xRRGGBB`.
pub type Color = u32;

/// The colours of the connection window's theme.
#[derive(Clone, Copy)]
pub struct Theme {
    pub background: Color,
    pub foreground: Color,
    pub muted: Color,
    pub border: Color,
    pub hover: Color,
    /// The face and the edge of a button.
    pub button: Color,
    pub button_border: Color,
    pub accent: Color,
    pub logo_outer: (Color, Color),
    pub logo_inner: (Color, Color),
}

pub const DANGER: Color = 0xEF4444;
pub const WHITE: Color = 0xFFFFFF;

impl Theme {
    pub fn current() -> Self {
        let dark = is_dark();
        let palette = crate::theme::current(dark);
        match dark {
            true => Self {
                background: 0x0A0A0A,
                foreground: 0xFAFAFA,
                muted: 0xA3A3A3,
                border: 0x262626,
                hover: 0x292929,
                button: 0x151515,
                button_border: 0x2F2F2F,
                accent: palette.progress,
                logo_outer: palette.logo_outer,
                logo_inner: palette.logo_inner,
            },
            false => Self {
                background: 0xFFFFFF,
                foreground: 0x0A0A0A,
                muted: 0x737373,
                border: 0xE5E5E5,
                hover: 0xE5E5E5,
                button: 0xFFFFFF,
                button_border: 0xE5E5E5,
                accent: palette.progress,
                logo_outer: palette.logo_outer,
                logo_inner: palette.logo_inner,
            },
        }
    }
}

pub fn is_dark() -> bool {
    let (mut light, mut size) = (1u32, 4u32);
    // SAFETY: the buffer has the size that is passed.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    let system_dark = result.is_ok() && light == 0;
    crate::theme::effective_is_dark(system_dark)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    pub const fn new(left: f32, top: f32, width: f32, height: f32) -> Self {
        Self {
            left,
            top,
            width,
            height,
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        (self.left..self.left + self.width).contains(&x)
            && (self.top..self.top + self.height).contains(&y)
    }

    pub fn inset(self, by: f32) -> Self {
        Self::new(
            self.left + by,
            self.top + by,
            self.width - 2.0 * by,
            self.height - 2.0 * by,
        )
    }

    fn rect(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.left,
            top: self.top,
            right: self.left + self.width,
            bottom: self.top + self.height,
        }
    }
}

/// Symbols of the Windows icon font.
#[derive(Clone, Copy)]
#[repr(u16)]
pub enum Glyph {
    Minimize = 0xE921,
    Maximize = 0xE922,
    Restore = 0xE923,
    Close = 0xE8BB,
    FullScreen = 0xE740,
    Pin = 0xE718,
    Unpin = 0xE77A,
    Keyboard = 0xE765,
    Paste = 0xE77F,
    Camera = 0xE722,
    Refresh = 0xE72C,
    SmartSizing = 0xE9A6,
    Computer = 0xE7F4,
    Download = 0xE896,
    Power = 0xE7E8,
    OpenInNew = 0xE8A7,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    /// On one line, cut off with an ellipsis.
    Line,
    /// Like `Line`, in the middle.
    Center,
    /// On as many lines as needed, from the top.
    Wrap,
    /// Like `Wrap`, in bold.
    Heading,
}

impl Align {
    fn wraps(self) -> bool {
        matches!(self, Self::Wrap | Self::Heading)
    }

    fn weight(self) -> DWRITE_FONT_WEIGHT {
        match self {
            Self::Heading => DWRITE_FONT_WEIGHT_SEMI_BOLD,
            _ => DWRITE_FONT_WEIGHT_NORMAL,
        }
    }
}

pub struct Painter {
    d2d: ID2D1Factory,
    write: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    ellipsis: IDWriteInlineObject,
    /// Windows 11 has a newer icon font with the same symbols.
    icons: &'static str,
}

impl Painter {
    pub fn new() -> Result<Self> {
        // SAFETY: plain creation calls with valid descriptions.
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let target = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                ..Default::default()
            })?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = target.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
            let mut fonts = None;
            write.GetSystemFontCollection(&mut fonts, false)?;
            let (mut index, mut exists) = (0, false.into());
            if let Some(fonts) = fonts {
                fonts.FindFamilyName(w!("Segoe Fluent Icons"), &mut index, &mut exists)?;
            }
            let icons = if exists.as_bool() {
                "Segoe Fluent Icons"
            } else {
                "Segoe MDL2 Assets"
            };
            let ellipsis = write.CreateEllipsisTrimmingSign(&format(
                &write,
                "Segoe UI",
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
            )?)?;
            Ok(Self {
                d2d,
                write,
                target,
                brush,
                ellipsis,
                icons,
            })
        }
    }

    /// Draws a picture of `size` real pixels.
    pub fn draw(
        &self,
        size: (i32, i32),
        dpi: u32,
        draw: impl FnOnce(&Graphics<'_>),
    ) -> Result<Picture> {
        let picture = Picture::new(size)?;
        let area = RECT {
            left: 0,
            top: 0,
            right: size.0,
            bottom: size.1,
        };
        // SAFETY: the picture's context outlives the drawing.
        unsafe {
            self.target.BindDC(picture.context, &area)?;
            self.target.SetDpi(dpi as f32, dpi as f32);
            self.target.BeginDraw();
            self.target.Clear(None);
            draw(&Graphics { painter: self });
            self.target.EndDraw(None, None)?;
        }
        Ok(picture)
    }

    /// The width and height of a text that is wrapped at `width`.
    pub fn measure(&self, text: &str, size: f32, width: f32, align: Align) -> (f32, f32) {
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: plain calls; the text outlives them.
        let result = unsafe {
            format(&self.write, "Segoe UI", size, align.weight())
                .and_then(|format| self.write.CreateTextLayout(&text, &format, width, f32::MAX))
                .and_then(|layout| layout.GetMetrics(&mut metrics))
        };
        if let Err(error) = result {
            tracing::warn!(%error, "Unable to measure text");
        }
        (
            metrics.widthIncludingTrailingWhitespace.ceil(),
            metrics.height.ceil(),
        )
    }
}

fn format(
    write: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
) -> Result<IDWriteTextFormat> {
    let family = crate::win::wide(family);
    // SAFETY: the name outlives the call.
    unsafe {
        write.CreateTextFormat(
            windows::core::PCWSTR(family.as_ptr()),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!(""),
        )
    }
}

pub struct Graphics<'a> {
    painter: &'a Painter,
}

impl Graphics<'_> {
    fn brush(&self, color: Color) -> &ID2D1SolidColorBrush {
        let channel = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
        // SAFETY: plain call.
        unsafe {
            self.painter.brush.SetColor(&D2D1_COLOR_F {
                r: channel(16),
                g: channel(8),
                b: channel(0),
                a: 1.0,
            })
        };
        &self.painter.brush
    }

    pub fn fill(&self, area: Area, radius: f32, color: Color) {
        let shape = D2D1_ROUNDED_RECT {
            rect: area.rect(),
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: only called between BeginDraw and EndDraw.
        unsafe {
            self.painter
                .target
                .FillRoundedRectangle(&shape, self.brush(color))
        };
    }

    /// Draws a line of one unit just inside the area.
    pub fn outline(&self, area: Area, radius: f32, color: Color) {
        let shape = D2D1_ROUNDED_RECT {
            rect: area.inset(0.5).rect(),
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: only called between BeginDraw and EndDraw.
        unsafe {
            self.painter
                .target
                .DrawRoundedRectangle(&shape, self.brush(color), 1.0, None)
        };
    }

    pub fn text(&self, text: &str, area: Area, size: f32, color: Color, align: Align) {
        self.draw_text(text, "Segoe UI", area, size, color, align);
    }

    pub fn glyph(&self, glyph: Glyph, area: Area, size: f32, color: Color) {
        let text = String::from_utf16_lossy(&[glyph as u16]);
        self.draw_text(&text, self.painter.icons, area, size, color, Align::Center);
    }

    fn draw_text(
        &self,
        text: &str,
        family: &str,
        area: Area,
        size: f32,
        color: Color,
        align: Align,
    ) {
        let text: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: only called between BeginDraw and EndDraw; the text outlives the calls.
        let result = unsafe {
            format(&self.painter.write, family, size, align.weight()).and_then(|format| {
                let wrap = align.wraps();
                format.SetWordWrapping(if wrap {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                })?;
                format.SetParagraphAlignment(match wrap {
                    true => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                    false => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                })?;
                format.SetTextAlignment(match align {
                    Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                    _ => DWRITE_TEXT_ALIGNMENT_LEADING,
                })?;
                if !wrap {
                    let trimming = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    };
                    format.SetTrimming(&trimming, &self.painter.ellipsis)?;
                }
                self.painter.target.DrawText(
                    &text,
                    &format,
                    &area.rect(),
                    self.brush(color),
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                Ok(())
            })
        };
        if let Err(error) = result {
            tracing::warn!(%error, "Unable to draw text");
        }
    }

    /// The program's icon, like `rdp-rust.svg`.
    pub fn logo(&self, left: f32, top: f32, size: f32) {
        use windows::Win32::Graphics::Direct2D::{
            Common::D2D1_GRADIENT_STOP, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
            D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
        };
        const POINTER: [(f32, f32); 4] = [(7., 7.), (19., 12.), (14., 14.), (12., 19.)];
        let unit = size / 24.0;
        let layer = |inset: f32, radius: f32, slope: f32, start: Color, end: Color| {
            let x = left + inset * unit;
            let y = top + inset * unit;
            let side = size - 2.0 * inset * unit;
            let area = Area::new(x, y, side, side);
            let radius = radius * unit;
            let shape = D2D1_ROUNDED_RECT {
                rect: area.rect(),
                radiusX: radius,
                radiusY: radius,
            };
            // SAFETY: both color stops are copied before the shared brush is reused.
            let result: Result<()> = unsafe {
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.,
                        color: self.brush(start).GetColor(),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.,
                        color: self.brush(end).GetColor(),
                    },
                ];
                let axis = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: Vector2 { X: x, Y: y },
                    endPoint: Vector2 {
                        X: x + slope * side,
                        Y: y + side,
                    },
                };
                let target = &self.painter.target;
                target
                    .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                    .and_then(|colors| target.CreateLinearGradientBrush(&axis, None, &colors))
                    .map(|brush| target.FillRoundedRectangle(&shape, &brush))
            };
            if result.is_err() {
                self.fill(area, radius, start);
            }
        };
        let theme = Theme::current();
        layer(1., 5., 0.35, theme.logo_outer.0, theme.logo_outer.1);
        layer(3.5, 3., 0.25, theme.logo_inner.0, theme.logo_inner.1);
        let points = POINTER.map(|(x, y)| Vector2 {
            X: left + x * unit,
            Y: top + y * unit,
        });
        // SAFETY: only called between BeginDraw and EndDraw.
        let result = unsafe {
            self.painter.d2d.CreatePathGeometry().and_then(|path| {
                let sink = path.Open()?;
                sink.BeginFigure(points[0], D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLines(&points[1..]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                sink.Close()?;
                self.painter
                    .target
                    .FillGeometry(&path, self.brush(0xFFFFFF), None);
                Ok(())
            })
        };
        if let Err(error) = result {
            tracing::warn!(%error, "Unable to draw the icon");
        }
    }
}

/// A finished drawing with transparency.
pub struct Picture {
    context: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    size: (i32, i32),
}

impl Picture {
    fn new(size: (i32, i32)) -> Result<Self> {
        let description = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.0.max(1),
                // Negative for rows from top to bottom.
                biHeight: -size.1.max(1),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = std::ptr::null_mut();
        // SAFETY: the description is valid. The context and the bitmap are freed in `drop`.
        unsafe {
            let bitmap =
                CreateDIBSection(None, &description, DIB_RGB_COLORS, &mut pixels, None, 0)?;
            let context = CreateCompatibleDC(None);
            let previous = SelectObject(context, bitmap.into());
            Ok(Self {
                context,
                bitmap,
                previous,
                size,
            })
        }
    }

    /// Copies the picture into a window that has no transparency.
    pub fn copy_to(&self, target: HDC, left: i32, top: i32) {
        // SAFETY: both contexts are valid.
        let result = unsafe {
            BitBlt(
                target,
                left,
                top,
                self.size.0,
                self.size.1,
                Some(self.context),
                0,
                0,
                SRCCOPY,
            )
        };
        if let Err(error) = result {
            tracing::warn!(%error, "Unable to show a drawing");
        }
    }

    /// Makes the picture the contents of a layered window of the same size.
    pub fn show_in(&self, window: HWND, opacity: u8) {
        let size = SIZE {
            cx: self.size.0,
            cy: self.size.1,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: opacity,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        // SAFETY: the context holds a bitmap of this size, and the references outlive the call.
        let result = unsafe {
            UpdateLayeredWindow(
                window,
                None,
                None,
                Some(&size),
                Some(self.context),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };
        if let Err(error) = result {
            tracing::warn!(%error, "Unable to show a drawing");
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: this is the only owner of both.
        unsafe {
            SelectObject(self.context, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.context);
        }
    }
}
