//! Where the remote desktop appears in the window.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    desktop: (u16, u16),
}

impl View {
    /// Centers the desktop. It keeps its size when it fits and `stretch` is off; otherwise it is
    /// scaled to fit with its proportions kept. `above` is the height of what sits on top of it.
    pub fn new(window: (u32, u32), above: u32, desktop: (u16, u16), stretch: bool) -> Self {
        let (window_width, window_height) = (window.0 as f32, window.1 as f32);
        let (width, height) = (f32::from(desktop.0), f32::from(desktop.1));
        if width == 0.0 || height == 0.0 {
            return Self::default();
        }
        let fit = (window_width / width).min(window_height / height);
        let factor = if stretch || fit < 1.0 { fit } else { 1.0 };
        let (width, height) = (width * factor, height * factor);
        Self {
            // Whole pixels, so that an unscaled desktop stays sharp.
            left: ((window_width - width) / 2.0).floor(),
            top: ((window_height - height) / 2.0).floor() + above as f32,
            width,
            height,
            desktop,
        }
    }

    pub fn is_scaled(&self) -> bool {
        self.width != f32::from(self.desktop.0)
    }

    /// The remote position under a window position, kept inside the desktop.
    pub fn to_remote(self, x: i32, y: i32) -> (u16, u16) {
        let place = |value: i32, start: f32, length: f32, size: u16| {
            if length <= 0.0 {
                return 0;
            }
            let position = (value as f32 + 0.5 - start) * f32::from(size) / length;
            position.clamp(0.0, f32::from(size.max(1) - 1)) as u16
        };
        (
            place(x, self.left, self.width, self.desktop.0),
            place(y, self.top, self.height, self.desktop.1),
        )
    }

    /// The window position that shows a remote position.
    pub fn to_window(self, x: u16, y: u16) -> (i32, i32) {
        let place = |value: u16, start: f32, length: f32, size: u16| {
            (start + (f32::from(value) + 0.5) * length / f32::from(size.max(1))) as i32
        };
        (
            place(x, self.left, self.width, self.desktop.0),
            place(y, self.top, self.height, self.desktop.1),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smaller_desktop_is_centered_unscaled() {
        let view = View::new((1000, 800), 0, (800, 600), false);
        assert_eq!(
            (view.left, view.top, view.width, view.height),
            (100.0, 100.0, 800.0, 600.0)
        );
        assert!(!view.is_scaled());
        assert_eq!(view.to_remote(100, 100), (0, 0));
        assert_eq!(view.to_remote(899, 699), (799, 599));
        assert_eq!(view.to_remote(0, 5000), (0, 599));
    }

    #[test]
    fn a_larger_desktop_shrinks_with_its_proportions() {
        let view = View::new((960, 1000), 0, (1920, 1080), false);
        assert_eq!(
            (view.left, view.top, view.width, view.height),
            (0.0, 230.0, 960.0, 540.0)
        );
        assert!(view.is_scaled());
    }

    #[test]
    fn a_title_bar_moves_the_picture_down() {
        let view = View::new((800, 600), 36, (800, 600), false);
        assert_eq!((view.left, view.top), (0.0, 36.0));
        assert_eq!(view.to_remote(5, 36), (5, 0));
        assert_eq!(view.to_window(5, 0), (5, 36));
    }

    #[test]
    fn stretching_enlarges() {
        let view = View::new((1600, 1200), 0, (800, 600), true);
        assert_eq!((view.width, view.height), (1600.0, 1200.0));
    }

    #[test]
    fn positions_survive_the_round_trip() {
        for window in [(1920, 1080), (3840, 2160), (2560, 1440)] {
            let view = View::new(window, 0, (1920, 1080), true);
            for x in (0..1920).step_by(7) {
                let (window_x, window_y) = view.to_window(x, 500);
                assert_eq!(view.to_remote(window_x, window_y), (x, 500));
            }
        }
    }

    #[test]
    fn nothing_to_show_is_harmless() {
        let view = View::new((0, 0), 0, (0, 0), true);
        assert_eq!(view.to_remote(10, 10), (0, 0));
    }
}
