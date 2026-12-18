//! Wake-on-LAN magic packet sender and TCP port reachability probe.

use std::net::{TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Parses a MAC address formatted as `AA:BB:CC:DD:EE:FF`, `AA-BB-CC-DD-EE-FF`,
/// `AABB.CCDD.EEFF`, or `AABBCCDDEEFF`.
pub fn parse_mac(text: &str) -> Option<[u8; 6]> {
    let hex: String = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, ':' | '-' | '.' | ' '))
        .collect();
    if hex.len() != 12 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut mac = [0u8; 6];
    for (slot, chunk) in mac.iter_mut().zip(hex.as_bytes().chunks_exact(2)) {
        let pair = std::str::from_utf8(chunk).ok()?;
        *slot = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(mac)
}

/// Formats a MAC address in canonical `AA:BB:CC:DD:EE:FF` notation.
pub fn format_mac(mac: [u8; 6]) -> String {
    format!(
        "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    )
}

/// Builds a standard 102-byte Wake-on-LAN magic packet (`6x 0xFF` followed by `16x mac`).
pub fn magic_packet(mac: [u8; 6]) -> [u8; 102] {
    let mut packet = [0u8; 102];
    packet[..6].fill(0xFF);
    for chunk in packet[6..].chunks_exact_mut(6) {
        chunk.copy_from_slice(&mac);
    }
    packet
}

/// Broadcasts a Wake-on-LAN magic packet over UDP to ports 9 and 7.
pub fn send_magic_packet(mac: [u8; 6]) -> std::io::Result<()> {
    let packet = magic_packet(mac);
    let socket = UdpSocket::bind("0.0.0.0:0")?;
    socket.set_broadcast(true)?;
    socket.send_to(&packet, "255.255.255.255:9")?;
    let _ = socket.send_to(&packet, "255.255.255.255:7");
    Ok(())
}

/// Checks whether `host:port` accepts a TCP connection within `timeout`.
pub fn is_port_reachable(host: &str, port: u16, timeout: Duration) -> bool {
    let host = host.trim();
    if host.is_empty() {
        return false;
    }
    let Ok(addrs) = (host, port).to_socket_addrs() else {
        return false;
    };
    for addr in addrs {
        if TcpStream::connect_timeout(&addr, timeout).is_ok() {
            return true;
        }
    }
    false
}

/// Sends a Wake-on-LAN magic packet if `host:port` is not already reachable, and polls until the
/// port responds, `cancelled` becomes true, or `max_wait` expires.
pub fn wake_and_wait(
    mac: [u8; 6],
    host: &str,
    port: u16,
    max_wait: Duration,
    cancelled: &AtomicBool,
) -> bool {
    if is_port_reachable(host, port, Duration::from_millis(600)) {
        return true;
    }
    let start = Instant::now();
    let mut last_sent = Instant::now()
        .checked_sub(Duration::from_secs(10))
        .unwrap_or(start);

    while start.elapsed() < max_wait {
        if cancelled.load(Ordering::Relaxed) {
            return false;
        }
        if last_sent.elapsed() >= Duration::from_secs(5) {
            if let Err(error) = send_magic_packet(mac) {
                tracing::warn!(%error, mac = %format_mac(mac), "Unable to send Wake-on-LAN packet");
            }
            last_sent = Instant::now();
        }
        if is_port_reachable(host, port, Duration::from_millis(800)) {
            return true;
        }
        // Sleep in small slices so Cancel responds promptly.
        for _ in 0..8 {
            if cancelled.load(Ordering::Relaxed) || start.elapsed() >= max_wait {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_formats_mac_addresses() {
        let expected = [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF];
        assert_eq!(parse_mac("aa:bb:cc:dd:ee:ff"), Some(expected));
        assert_eq!(parse_mac("AA-BB-CC-DD-EE-FF"), Some(expected));
        assert_eq!(parse_mac("aabb.ccdd.eeff"), Some(expected));
        assert_eq!(parse_mac("AABBCCDDEEFF"), Some(expected));
        assert_eq!(format_mac(expected), "AA:BB:CC:DD:EE:FF");
        assert_eq!(parse_mac(""), None);
        assert_eq!(parse_mac("AA:BB:CC:DD:EE"), None);
        assert_eq!(parse_mac("GG:BB:CC:DD:EE:FF"), None);
    }

    #[test]
    fn builds_valid_102_byte_magic_packet() {
        let mac = [0x01, 0x23, 0x45, 0x67, 0x89, 0xAB];
        let packet = magic_packet(mac);
        assert_eq!(packet.len(), 102);
        assert_eq!(&packet[..6], &[0xFF; 6]);
        for i in 0..16 {
            assert_eq!(&packet[6 + i * 6..6 + (i + 1) * 6], &mac);
        }
    }
}
