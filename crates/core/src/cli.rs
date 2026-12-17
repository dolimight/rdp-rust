//! The command line, compatible with the switches `mstsc` documents.

use crate::settings::Settings;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cli {
    pub file: Option<String>,
    /// Open the file in the dialog instead of connecting.
    pub edit: bool,
    pub help: bool,
    /// Save nothing on this computer: no passwords and no bitmap cache.
    pub public: bool,
    overrides: Vec<(&'static str, Override)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Override {
    Int(i64),
    Text(String),
}

/// How to call the program.
pub const USAGE: &str = "\
rdp-rust [<connection file>] [<switches>]
rdp-rust /edit <connection file>";

/// The switches and what they do.
pub const SWITCHES: &[(&str, &str)] = &[
    ("/v:<computer[:port]>", "Computer to connect to"),
    ("/g:<gateway>", "RD Gateway to use, always"),
    ("/f", "Full screen"),
    ("/multimon", "Use all monitors in full screen"),
    ("/span", "Span the desktop across monitors"),
    ("/w:<width> /h:<height>", "Size of the window"),
    ("/admin", "Administrative session"),
    ("/prompt", "Always ask for the password"),
    ("/public", "Save no passwords or pictures"),
    ("/restrictedAdmin", "Keep the password on this PC"),
    ("/remoteGuard", "Use Remote Credential Guard"),
    ("/vmconnect:<vm-id>", "Connect to a Hyper-V VM console"),
    ("/edit", "Open the file for editing"),
];

impl Cli {
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut cli = Self::default();
        for arg in args {
            let Some(switch) = arg.strip_prefix(['/', '-']) else {
                if cli.file.replace(arg).is_some() {
                    return Err("Give one connection file.".into());
                }
                continue;
            };
            let (name, value) = match switch.split_once(':') {
                Some((name, value)) => (name, Some(value)),
                None => (switch, None),
            };
            let needed = || {
                value
                    .filter(|v| !v.is_empty())
                    .ok_or_else(|| format!("/{name} needs a value."))
            };
            let number = || {
                let value = needed()?;
                value
                    .parse::<u16>()
                    .ok()
                    .filter(|n| (200..=8192).contains(n))
                    .map(i64::from)
                    .ok_or_else(|| format!("/{name} must be a number from 200 to 8192."))
            };
            let mut set = |key, value| cli.overrides.push((key, value));
            match name.to_ascii_lowercase().as_str() {
                "v" => set("full address", Override::Text(needed()?.into())),
                "g" => {
                    set("gatewayhostname", Override::Text(needed()?.into()));
                    set("gatewayusagemethod", Override::Int(1));
                }
                "w" => {
                    set("desktopwidth", Override::Int(number()?));
                    set("screen mode id", Override::Int(1));
                }
                "h" => {
                    set("desktopheight", Override::Int(number()?));
                    set("screen mode id", Override::Int(1));
                }
                "f" => set("screen mode id", Override::Int(2)),
                "multimon" => {
                    set("use multimon", Override::Int(1));
                    set("screen mode id", Override::Int(2));
                }
                "span" => {
                    set("span monitors", Override::Int(1));
                    set("screen mode id", Override::Int(2));
                }
                "admin" | "console" => set("administrative session", Override::Int(1)),
                "prompt" => set("prompt for credentials", Override::Int(1)),
                "restrictedadmin" => set("restricted admin", Override::Int(1)),
                "remoteguard" => set("remote guard", Override::Int(1)),
                "vmconnect" => set("vmconnect", Override::Text(needed()?.into())),
                "public" => cli.public = true,
                "edit" => cli.edit = true,
                "?" | "help" => cli.help = true,
                _ => return Err(format!("RDP Rust does not support /{name}.")),
            }
        }
        if cli.edit && cli.file.is_none() {
            return Err("/edit needs a connection file.".into());
        }
        Ok(cli)
    }

    /// Whether the command line says enough to connect without showing the dialog.
    pub fn connects(&self) -> bool {
        !self.edit
            && (self.file.is_some() || self.overrides.iter().any(|(key, _)| *key == "full address"))
    }

    /// Lays the switches over settings from a file.
    pub fn apply(&self, settings: &mut Settings) {
        for (key, value) in &self.overrides {
            match value {
                Override::Int(value) => settings.set_int(key, *value),
                Override::Text(value) => settings.set_text(key, value),
            }
        }
        if self.public {
            settings.set_int("bitmapcachepersistenable", 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Cli, String> {
        Cli::parse(line.split_whitespace().map(str::to_owned))
    }

    #[test]
    fn switches_override_the_file() {
        let cli = parse("IP.rdp /v:pc:3390 /g:gw /W:1600 /h:900 /admin").unwrap();
        assert!(cli.connects());
        let mut settings = Settings::default();
        settings.set_text("full address", "other");
        cli.apply(&mut settings);
        assert_eq!(settings.target().unwrap().to_string(), "pc:3390");
        assert_eq!(settings.gateway(), crate::settings::Gateway::Always);
        assert_eq!(
            (settings.int("desktopwidth"), settings.int("desktopheight")),
            (1600, 900)
        );
        assert_eq!(settings.int("screen mode id"), 1);
        assert!(settings.flag("administrative session"));
    }

    #[test]
    fn multimon_remote_guard_and_vmconnect_switches() {
        let cli = parse("/v:hv /multimon /remoteGuard /vmconnect:abc-123").unwrap();
        assert!(cli.connects());
        let mut settings = Settings::default();
        cli.apply(&mut settings);
        assert!(settings.flag("use multimon"));
        assert_eq!(settings.int("screen mode id"), 2);
        assert!(settings.flag("remote guard"));
        assert_eq!(settings.vmconnect_id(), Some("abc-123"));
        assert_eq!(settings.target().unwrap().to_string(), "hv:2179");
    }

    #[test]
    fn edit_and_empty_command_lines_show_the_dialog() {
        assert!(!parse("/edit a.rdp").unwrap().connects());
        assert!(!parse("").unwrap().connects());
        assert!(!parse("/f").unwrap().connects());
    }

    #[test]
    fn rejects_what_it_cannot_honour() {
        for line in [
            "/shadow:1",
            "/v",
            "/v:",
            "/w:10",
            "/w:x",
            "/edit",
            "a.rdp b.rdp",
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
    }
}
