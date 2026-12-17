//! Session-local display state and counters. Never retain a queue of full desktop images.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::Duration;

use crate::render::{Region, Renderer};

#[derive(Default)]
pub struct Metrics {
    pub network: crate::network::Counters,
    pub frames: AtomicU64,
    pub updates: AtomicU64,
    pub peak_depth: AtomicU64,
    pub max_delay_us: AtomicU64,
    pub input_count: AtomicU64,
}

impl Metrics {
    pub async fn report(&self, input: ironrdp_client::rdp::RdpInputSender) {
        loop {
            let start = std::time::Instant::now();
            tokio::time::sleep(Duration::from_secs(10)).await;
            let fps = self.frames.swap(0, Relaxed) as f64 / start.elapsed().as_secs_f64();
            tracing::info!(
                target:"rdp_performance",
                fps = (fps * 10.0).round()/10.0,
                tcp_samples = self.network.tcp_samples.swap(0,Relaxed),
                peak_tcp_us = self.network.peak_tcp_us.swap(0,Relaxed),
                peak_rdp_ms = self.network.peak_rdp_ms.swap(0,Relaxed),
                outbound_retransmit_bytes = self.network.retransmitted.swap(0,Relaxed),
                tcp_timeout_episodes = self.network.timeouts.swap(0,Relaxed),
                max_process_us = input.take_peak_processing_us(),
                updates = self.updates.swap(0, Relaxed),
                input_events = self.input_count.swap(0, Relaxed),
                peak_input_queue = self.peak_depth.swap(0, Relaxed),
                max_input_queue_us = self.max_delay_us.swap(0, Relaxed),
                "Session performance"
            );
        }
    }
}

#[derive(Default)]
pub struct Frames {
    canvas: Mutex<Canvas>,
    pub ready: AtomicBool,
}

#[derive(Default)]
struct Canvas {
    size: (u16, u16),
    pixels: Vec<u32>,
    damage: Option<Region>,
}

impl Frames {
    /// Called only by the background compositor. One wake covers all patches until upload.
    pub fn apply(&self, size: (u16, u16), area: Region, pixels: Vec<u32>) -> bool {
        let (w, h) = size;
        let width = usize::from(area.right.saturating_sub(area.left));
        let height = usize::from(area.bottom.saturating_sub(area.top));
        if width == 0
            || height == 0
            || area.right > w
            || area.bottom > h
            || pixels.len() != width * height
        {
            return false;
        }
        let mut canvas = self.canvas.lock().unwrap();
        let stride = usize::from(w);
        let full = Region {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let resized = canvas.size != size;
        if width == stride && height == usize::from(h) {
            canvas.pixels = pixels;
        } else {
            if resized {
                canvas.pixels = vec![0; stride * usize::from(h)];
            }
            for (y, row) in pixels.chunks_exact(width).enumerate() {
                let offset = (usize::from(area.top) + y) * stride + usize::from(area.left);
                canvas.pixels[offset..offset + width].copy_from_slice(row);
            }
        }
        canvas.size = size;
        canvas.damage = Some(match canvas.damage {
            _ if resized => full,
            None => area,
            Some(old) => Region {
                left: old.left.min(area.left),
                top: old.top.min(area.top),
                right: old.right.max(area.right),
                bottom: old.bottom.max(area.bottom),
            },
        });
        !self.ready.swap(true, Relaxed)
    }

    /// D3D copies the source before UpdateSubresource returns. Release the lock before Present.
    pub fn upload(&self, renderer: &mut Renderer) -> windows::core::Result<()> {
        let mut canvas = self.canvas.lock().unwrap();
        self.ready.store(false, Relaxed);
        if let Some(region) = canvas.damage.take() {
            let stride = usize::from(canvas.size.0);
            let offset = usize::from(region.top) * stride + usize::from(region.left);
            renderer.update(canvas.size, region, &canvas.pixels[offset..], stride)?;
        }
        Ok(())
    }

    /// Returns a copy of the latest remote desktop pixels `(width, height, pixels)`.
    pub fn snapshot(&self) -> Option<(u16, u16, Vec<u32>)> {
        let canvas = self.canvas.lock().unwrap();
        if canvas.size.0 == 0 || canvas.size.1 == 0 || canvas.pixels.is_empty() {
            return None;
        }
        Some((canvas.size.0, canvas.size.1, canvas.pixels.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(left: u16, top: u16, right: u16, bottom: u16) -> Region {
        Region {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn bursts_preserve_partial_updates_with_one_wake() {
        let frames = Frames::default();
        assert!(frames.apply((4, 2), rect(0, 0, 4, 2), vec![1; 8]));
        for n in 2..=1000 {
            assert!(!frames.apply((4, 2), rect(1, 0, 3, 2), vec![n; 4]));
        }
        assert!(!frames.apply((4, 2), rect(2, 1, 4, 2), vec![8, 9]));
        assert_eq!(
            frames.canvas.lock().unwrap().pixels,
            [1, 1000, 1000, 1, 1, 1000, 8, 9]
        );
    }

    #[test]
    fn resize_clears_previous_pixels_and_invalid_damage_is_ignored() {
        let frames = Frames::default();
        frames.apply((4, 2), rect(0, 0, 4, 2), vec![1; 8]);
        frames.apply((2, 2), rect(1, 1, 2, 2), vec![7]);
        assert!(!frames.apply((2, 2), rect(1, 1, 3, 2), vec![8, 8]));
        let canvas = frames.canvas.lock().unwrap();
        assert_eq!(canvas.pixels, [0, 0, 0, 7]);
        assert_eq!(canvas.damage.unwrap().right, 2);
    }
}
