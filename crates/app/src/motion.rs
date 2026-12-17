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

/// Computes a bounded staggered duration so the first few items cascade smoothly without slowing
/// down large lists.
pub fn stagger_ms(index: usize, base_ms: u64, step_ms: u64) -> u64 {
    base_ms + step_ms * (index.min(8) as u64)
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
                    .opacity(0.15 + 0.85 * t)
            },
        )
        .into_any_element()
    }

    fn reveal_staggered(
        self,
        id: impl Into<ElementId>,
        index: usize,
        distance: f32,
        base_ms: u64,
        step_ms: u64,
    ) -> AnyElement {
        self.reveal(id, distance, stagger_ms(index, base_ms, step_ms))
    }

    fn slide_in_x(self, id: impl Into<ElementId>, distance: f32, ms: u64) -> AnyElement {
        if !enabled() {
            return self.into_any_element();
        }
        self.with_animation(
            id,
            Animation::new(Duration::from_millis(ms)).with_easing(ease),
            move |element, t| {
                element
                    .relative()
                    .left(px(distance * (1. - t)))
                    .opacity(0.15 + 0.85 * t)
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

    #[test]
    fn stagger_caps_duration_for_long_lists() {
        assert_eq!(super::stagger_ms(0, 150, 22), 150);
        assert_eq!(super::stagger_ms(3, 150, 22), 216);
        assert_eq!(
            super::stagger_ms(50, 150, 22),
            super::stagger_ms(8, 150, 22)
        );
    }
}
