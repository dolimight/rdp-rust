//! Short, local transitions. No work is scheduled on the RDP transport.
use gpui::{Animation, AnimationExt as _, AnyElement, ElementId, IntoElement, Styled, px};
use std::time::{Duration, Instant};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};

pub fn enabled() -> bool {
    let mut value = 0i32;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one Win32 BOOL.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut value).cast()),
            Default::default(),
        )
        .is_ok()
            && value != 0
    }
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0., 1.)).powi(3)
}

pub fn progress(start: Option<Instant>, ms: u32) -> f32 {
    start.map_or(1., |s| ease(s.elapsed().as_secs_f32() * 1000. / ms as f32))
}

pub trait Reveal: IntoElement + Styled + Sized + 'static {
    fn reveal(self, id: impl Into<ElementId>, distance: f32, ms: u64) -> AnyElement {
        if !enabled() {
            return self.into_any_element();
        }
        self.with_animation(
            id,
            Animation::new(Duration::from_millis(ms)).with_easing(ease),
            move |element, t| {
                element
                    .relative()
                    .top(px(distance * (1. - t)))
                    .opacity(0.25 + 0.75 * t)
            },
        )
        .into_any_element()
    }
}
impl<T: IntoElement + Styled + 'static> Reveal for T {}

#[cfg(test)]
mod tests {
    #[test]
    fn easing_finishes_without_overshoot() {
        assert_eq!(super::ease(0.), 0.);
        assert_eq!(super::ease(2.), 1.);
        assert!((0.5..1.).contains(&super::ease(0.5)));
    }
}
