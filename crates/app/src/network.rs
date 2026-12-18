//! Rates count encrypted traffic for one session, including its gateway framing.
//! RTT comes from RDP when available, otherwise from the connected TCP peer.
use std::os::windows::io::AsRawSocket;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows_sys::Win32::Networking::WinSock::{SIO_TCP_INFO, TCP_INFO_v0, WSAIoctl};

#[derive(Default)]
pub struct Counters {
    down: AtomicU64,
    up: AtomicU64,
    sampled: AtomicBool,
    tcp_us: AtomicU64,
    last: Mutex<Option<TcpSnapshot>>,
    pub tcp_samples: AtomicU64,
    pub peak_tcp_us: AtomicU64,
    pub peak_rdp_ms: AtomicU64,
    pub retransmitted: AtomicU64,
    pub timeouts: AtomicU64,
}

#[derive(Clone, Copy)]
struct TcpSnapshot {
    socket: u64,
    age: u64,
    retransmitted: u32,
    timeouts: u32,
}

impl Counters {
    pub fn observe(&self, socket: &tokio::net::TcpStream, down: usize, up: usize) {
        if down != 0 {
            self.down.fetch_add(down as u64, Relaxed);
        }
        if up != 0 {
            self.up.fetch_add(up as u64, Relaxed);
        }
        if self.sampled.load(Relaxed) || self.sampled.swap(true, Relaxed) {
            return;
        }
        let version = 0u32;
        let mut info = TCP_INFO_v0::default();
        let mut returned = 0;
        // SAFETY: the socket is borrowed through the synchronous call and both
        // buffers match TCP_INFO version 0. No callback or overlapped operation.
        let result = unsafe {
            WSAIoctl(
                socket.as_raw_socket() as usize,
                SIO_TCP_INFO,
                std::ptr::from_ref(&version).cast(),
                size_of::<u32>() as u32,
                std::ptr::from_mut(&mut info).cast(),
                size_of::<TCP_INFO_v0>() as u32,
                &mut returned,
                std::ptr::null_mut(),
                None,
            )
        };
        if result == 0 && returned as usize >= size_of::<TCP_INFO_v0>() {
            self.record(socket.as_raw_socket(), &info);
        }
    }

    fn record(&self, socket: u64, info: &TCP_INFO_v0) {
        let tcp_us = u64::from(info.RttUs);
        self.tcp_us.store(tcp_us, Relaxed);
        self.tcp_samples.fetch_add(1, Relaxed);
        self.peak_tcp_us.fetch_max(tcp_us, Relaxed);
        // Windows supplies cumulative *outgoing* retransmitted bytes. Never turn
        // these into an inferred packet loss percentage or subtract across connections.
        let current = TcpSnapshot {
            socket,
            age: info.ConnectionTimeMs,
            retransmitted: info.BytesRetrans,
            timeouts: info.TimeoutEpisodes,
        };
        if let Some(last) = self.last.lock().unwrap().replace(current)
            && last.socket == socket
            && current.age >= last.age
        {
            self.retransmitted.fetch_add(
                u64::from(current.retransmitted.saturating_sub(last.retransmitted)),
                Relaxed,
            );
            self.timeouts.fetch_add(
                u64::from(current.timeouts.saturating_sub(last.timeouts)),
                Relaxed,
            );
        }
    }

    pub fn sample(&self, elapsed: Duration, gateway: bool, rdp: Option<(Instant, u32)>) -> Sample {
        let seconds = elapsed.as_secs_f64().max(0.001);
        let rate =
            |bytes: &AtomicU64| (bytes.swap(0, Relaxed) as f64 * 8.0 / seconds).round() as u64;
        let tcp = self.tcp_us.swap(0, Relaxed);
        self.sampled.store(false, Relaxed);
        let (source, micros) = match rdp {
            Some((when, ms)) if when.elapsed() < Duration::from_secs(15) && ms > 0 => {
                ("RDP", u64::from(ms) * 1000)
            }
            _ => (if gateway { "GW" } else { "TCP" }, tcp),
        };
        Sample {
            down: rate(&self.down),
            up: rate(&self.up),
            source,
            micros,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Sample {
    pub down: u64,
    pub up: u64,
    pub source: &'static str,
    pub micros: u64,
}

impl Sample {
    pub fn latency(self) -> String {
        match self.micros {
            0 => "-".into(),
            1..=999 => "<1".into(),
            us => ((us + 500) / 1000).to_string(),
        }
    }
}

pub fn rate(bits: u64) -> (String, &'static str) {
    let (value, unit) = match bits {
        0..=999 => (bits as f64, "b/s"),
        1000..=999999 => (bits as f64 / 1000.0, "kb/s"),
        1000000..=999999999 => (bits as f64 / 1e6, "Mb/s"),
        _ => (bits as f64 / 1e9, "Gb/s"),
    };
    (
        if value < 10.0 && bits >= 1000 {
            format!("{value:.1}")
        } else {
            format!("{value:.0}")
        },
        unit,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rates_are_per_second_and_reset() {
        let counters = Counters::default();
        counters.down.store(250000, Relaxed);
        counters.up.store(500, Relaxed);
        counters.tcp_us.store(12500, Relaxed);
        let sample = counters.sample(Duration::from_secs(2), true, None);
        assert_eq!(rate(sample.down), ("1.0".into(), "Mb/s"));
        assert_eq!(rate(sample.up), ("2.0".into(), "kb/s"));
        assert_eq!(sample.source, "GW");
        assert_eq!(sample.latency(), "13");
        let idle = counters.sample(Duration::from_secs(1), true, None);
        assert_eq!(idle.down + idle.up, 0);
        assert_eq!(idle.latency(), "-");
    }
    #[test]
    fn tcp_counters_are_deltas_per_connection() {
        let counters = Counters::default();
        let mut info = TCP_INFO_v0 {
            BytesRetrans: 100,
            TimeoutEpisodes: 4,
            ConnectionTimeMs: 500,
            ..Default::default()
        };
        counters.record(1, &info);
        info.BytesRetrans += 44;
        info.TimeoutEpisodes += 1;
        counters.record(1, &info);
        counters.record(1, &info);
        info.BytesRetrans += 200;
        counters.record(2, &info);
        info.ConnectionTimeMs = 10;
        info.BytesRetrans += 80;
        counters.record(2, &info);
        assert_eq!(counters.retransmitted.load(Relaxed), 44);
        assert_eq!(counters.timeouts.load(Relaxed), 1);
    }
    #[test]
    fn prefer_fresh_rdp_latency() {
        let counters = Counters::default();
        let sample = counters.sample(Duration::from_secs(1), true, Some((Instant::now(), 47)));
        assert_eq!(sample.source, "RDP");
        assert_eq!(sample.latency(), "47");
    }
}
