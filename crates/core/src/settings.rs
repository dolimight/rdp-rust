//! Connection settings: an `.rdp` file plus the defaults `mstsc` applies to missing keys.

use crate::{
    address::Address,
    rdp_file::{RdpFile, Value},
};

/// Fallback values for absent or incorrectly typed integer settings.
const INT_DEFAULTS: &[(&str, i64)] = &[
    ("administrative session", 0),
    ("allow desktop composition", 0),
    ("allow font smoothing", 1), // mstsc: follows the connection type
    ("audiocapturemode", 0),
    ("audiomode", 0),
    ("audioqualitymode", 0),
    ("authentication level", 2),
    ("autoreconnect max retries", 20), // mstsc: 5. Attempts here are one second apart, not ten.
    ("autoreconnection enabled", 1),
    ("bitmapcachepersistenable", 1),
    ("compression", 1),
    ("connection type", 7),
    ("desktopheight", 0),
    ("desktopwidth", 0),
    ("disable cursor setting", 0),
    ("disable full window drag", 0),
    ("disable menu anims", 0),
    ("disable themes", 0),
    ("disable wallpaper", 0),
    ("displayconnectionbar", 1),
    ("dynamic resolution", 1),
    ("enable text input", 1),
    ("enablecredsspsupport", 1),
    ("gatewayusagemethod", 4),
    ("keyboardhook", 2),
    ("prompt for credentials", 0),
    ("promptcredentialonce", 1),
    ("redirectcameras", 0),
    ("redirectclipboard", 1),
    ("redirectprinters", 1),
    ("redirectsmartcards", 1),
    ("remote guard", 0),
    ("screen mode id", 2), // mstsc: 0, which it later turns into full screen
    ("server port", 3389),
    ("session bpp", 32), // mstsc: 16
    ("smart sizing", 0),
    ("span monitors", 0),
    ("use graphics pipeline", 1),
    ("use h264", 1),
    ("use multimon", 0),
    ("use udp transport", 1),
    ("vmconnect basic", 0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gateway {
    Never,
    Always,
    /// Try the computer directly, then through the gateway.
    Fallback,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settings {
    pub file: RdpFile,
}

impl Settings {
    pub fn int(&self, key: &str) -> i64 {
        match self.file.get(key) {
            Some(Value::Int(value)) => *value,
            _ => INT_DEFAULTS
                .iter()
                .find(|(name, _)| *name == key)
                .map_or(0, |(_, value)| *value),
        }
    }

    pub fn flag(&self, key: &str) -> bool {
        self.int(key) != 0
    }

    pub fn text(&self, key: &str) -> &str {
        match self.file.get(key) {
            Some(Value::Str(value)) => value,
            _ => "",
        }
    }

    pub fn set_int(&mut self, key: &str, value: i64) {
        self.file.set(key, Value::Int(value));
    }

    pub fn set_text(&mut self, key: &str, value: &str) {
        self.file.set(key, Value::Str(value.to_owned()));
    }

    /// The computer to connect to, with its port filled in.
    pub fn target(&self) -> Option<Address> {
        let text = [
            self.text("full address"),
            self.text("alternate full address"),
        ]
        .into_iter()
        .find(|t| !t.is_empty())?;
        let mut address = Address::parse(text)?;
        if address.port.is_none() {
            let default_port = if self.vmconnect_id().is_some() {
                2179
            } else {
                u16::try_from(self.int("server port"))
                    .ok()
                    .filter(|&port| port != 0)?
            };
            address.port = Some(default_port);
        }
        Some(address)
    }

    /// Hyper-V VM GUID when connecting via VMConnect (`pcb` or `vmconnect`), if set.
    pub fn vmconnect_id(&self) -> Option<&str> {
        [self.text("vmconnect"), self.text("pcb")]
            .into_iter()
            .map(str::trim)
            .find(|value| !value.is_empty())
    }

    /// Effective `camerastoredirect` value: explicit list, or `*` when `redirectcameras` is enabled.
    pub fn cameras_to_redirect(&self) -> &str {
        let explicit = self.text("camerastoredirect").trim();
        if !explicit.is_empty() {
            explicit
        } else if self.flag("redirectcameras") {
            "*"
        } else {
            ""
        }
    }

    pub fn gateway(&self) -> Gateway {
        match self.int("gatewayusagemethod") {
            _ if self.text("gatewayhostname").trim().is_empty() => Gateway::Never,
            1 => Gateway::Always,
            2 => Gateway::Fallback,
            _ => Gateway::Never,
        }
    }

    /// The gateway with its port filled in.
    pub fn gateway_address(&self) -> Option<Address> {
        let mut address = Address::parse(self.text("gatewayhostname"))?;
        address.port.get_or_insert(443);
        Some(address)
    }

    /// Whether a server whose identity cannot be verified may be accepted at all.
    ///
    /// Level 1 forbids it. Level 0, connect without asking, is treated as level 2, ask.
    pub fn may_accept_unverified_server(&self) -> bool {
        self.int("authentication level") != 1
    }

    /// `(user, domain)`, split from `DOMAIN\user` when the file has no separate domain.
    pub fn user(&self) -> (String, String) {
        split_user(self.text("username"), self.text("domain"))
    }

    /// What the connection lets the remote computer reach, in words for a prompt.
    pub fn redirections(&self) -> Vec<&'static str> {
        let mut list = Vec::new();
        let mut add = |wanted: bool, name| {
            if wanted {
                list.push(name)
            }
        };
        add(self.flag("redirectclipboard"), "Clipboard");
        add(!self.text("drivestoredirect").is_empty(), "Drives");
        add(self.flag("redirectprinters"), "Printers");
        add(self.flag("redirectsmartcards"), "Smart cards");
        add(self.flag("redirectcomports"), "Ports");
        add(self.flag("redirectwebauthn"), "Security keys");
        add(self.flag("audiocapturemode"), "Microphone");
        add(!self.cameras_to_redirect().is_empty(), "Cameras");
        list
    }
}

pub fn split_user(user: &str, domain: &str) -> (String, String) {
    match user.split_once('\\') {
        Some((domain, user)) => (user.to_owned(), domain.to_owned()),
        None => (user.to_owned(), domain.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(text: &str) -> Settings {
        Settings {
            file: RdpFile::parse(text.as_bytes()).unwrap(),
        }
    }

    #[test]
    fn integer_defaults_and_file_overrides() {
        let defaults = settings("");
        let mut keys = std::collections::HashSet::new();
        for &(key, value) in INT_DEFAULTS {
            assert!(keys.insert(key.to_ascii_lowercase()), "duplicate {key}");
            assert_eq!(defaults.int(key), value, "{key}");
            let override_value = value + 1;
            let file = settings(&format!("{key}:i:{override_value}"));
            assert_eq!(file.int(key), override_value, "{key}");
            assert_eq!(settings(&format!("{key}:s:bad")).int(key), value, "{key}");
        }
        assert_eq!(defaults.int("authentication level"), 2);
        assert!(defaults.flag("enablecredsspsupport"));
        assert!(!defaults.flag("administrative session"));
        assert!(!defaults.flag("audiocapturemode"));
        assert_eq!(defaults.int("server port"), 3389);
    }

    #[test]
    fn target_uses_the_embedded_port_first() {
        assert_eq!(
            settings("full address:s:pc\nserver port:i:3390")
                .target()
                .unwrap()
                .to_string(),
            "pc:3390"
        );
        assert_eq!(
            settings("full address:s:pc:1\nserver port:i:2")
                .target()
                .unwrap()
                .to_string(),
            "pc:1"
        );
        assert_eq!(
            settings("full address:s:pc").target().unwrap().to_string(),
            "pc:3389"
        );
        assert_eq!(
            settings("full address:s:pc\nserver port:i:70000").target(),
            None
        );
        assert_eq!(settings("").target(), None);
    }

    #[test]
    fn gateway_needs_a_name_and_a_method() {
        assert_eq!(
            settings("gatewayhostname:s:gw\ngatewayusagemethod:i:1").gateway(),
            Gateway::Always
        );
        assert_eq!(
            settings("gatewayhostname:s:gw\ngatewayusagemethod:i:2").gateway(),
            Gateway::Fallback
        );
        assert_eq!(settings("gatewayhostname:s:gw").gateway(), Gateway::Never);
        assert_eq!(settings("gatewayusagemethod:i:1").gateway(), Gateway::Never);
        assert_eq!(
            settings("gatewayhostname:s:gw")
                .gateway_address()
                .unwrap()
                .to_string(),
            "gw:443"
        );
    }

    #[test]
    fn level_zero_still_asks() {
        assert!(settings("authentication level:i:0").may_accept_unverified_server());
        assert!(!settings("authentication level:i:1").may_accept_unverified_server());
    }

    #[test]
    fn splits_down_level_user_names() {
        assert_eq!(
            settings("username:s:CORP\\me").user(),
            ("me".into(), "CORP".into())
        );
        assert_eq!(
            settings("username:s:me@corp.example").user(),
            ("me@corp.example".into(), "".into())
        );
    }

    #[test]
    fn vmconnect_defaults_port_to_2179_and_cameras_show_in_redirections() {
        let vm = settings(
            "full address:s:hyperv-host\nvmconnect:s:11111111-2222-3333-4444-555555555555",
        );
        assert_eq!(
            vm.vmconnect_id(),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert_eq!(vm.target().unwrap().to_string(), "hyperv-host:2179");
        assert!(
            settings("redirectcameras:i:1")
                .redirections()
                .contains(&"Cameras")
        );
        assert_eq!(settings("redirectcameras:i:1").cameras_to_redirect(), "*");
        assert_eq!(
            settings("camerastoredirect:s:USB Cam").cameras_to_redirect(),
            "USB Cam"
        );
    }
}
