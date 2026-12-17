//! `host`, `host:port`, `[v6]` and `[v6]:port`.

use std::{fmt, net::Ipv6Addr};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    pub port: Option<u16>,
}

impl Address {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (host, port) = if let Some(rest) = text.strip_prefix('[') {
            let (host, tail) = rest.split_once(']')?;
            host.parse::<Ipv6Addr>().ok()?;
            (
                host,
                if tail.is_empty() {
                    None
                } else {
                    Some(tail.strip_prefix(':')?)
                },
            )
        } else if text.parse::<Ipv6Addr>().is_ok() {
            (text, None)
        } else {
            match text.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (text, None),
            }
        };
        if host.is_empty()
            || host.contains(|c: char| c.is_whitespace() || c.is_control() || "/\\\"".contains(c))
        {
            return None;
        }
        let port = match port {
            Some(port) => Some(port.parse::<u16>().ok().filter(|&port| port != 0)?),
            None => None,
        };
        Some(Self {
            host: host.to_owned(),
            port,
        })
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let v6 = self.host.contains(':');
        match self.port {
            Some(port) if v6 => write!(f, "[{}]:{port}", self.host),
            Some(port) => write!(f, "{}:{port}", self.host),
            None => f.write_str(&self.host),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hosts_and_ports() {
        let parse = |text| Address::parse(text).map(|a| (a.host, a.port));
        assert_eq!(parse("pc"), Some(("pc".into(), None)));
        assert_eq!(
            parse(" 10.0.0.4:3390 "),
            Some(("10.0.0.4".into(), Some(3390)))
        );
        assert_eq!(parse("fe80::1"), Some(("fe80::1".into(), None)));
        assert_eq!(
            parse("[fe80::1]:3390"),
            Some(("fe80::1".into(), Some(3390)))
        );
        for bad in [
            "",
            ":3389",
            "pc:",
            "pc:0",
            "pc:70000",
            "a b",
            "[pc]:1",
            "[fe80::1]x",
            "pc:1:2",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn displays_what_it_parses() {
        for text in ["pc", "pc:3390", "fe80::1", "[fe80::1]:3390"] {
            assert_eq!(Address::parse(text).unwrap().to_string(), text);
        }
    }
}
