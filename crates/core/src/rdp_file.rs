//! The `.rdp` file format: one `name:type:value` per line.
//!
//! Unknown keys, odd lines, line order, the encoding and the line endings all survive a load and
//! save, so a file that is opened and saved unchanged stays identical.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Int(i64),
    Str(String),
    /// Type `b`: hexadecimal text, kept as written.
    Binary(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Line {
    /// The text as read. Cleared when the value changes, so untouched lines keep their spelling.
    raw: Option<String>,
    entry: Option<(String, Value)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encoding {
    Utf8 { bom: bool },
    Utf16Le,
    Utf16Be,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RdpFile {
    encoding: Encoding,
    newline: &'static str,
    ends_with_newline: bool,
    lines: Vec<Line>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeError;

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the file is not UTF-8 or UTF-16 text")
    }
}

impl std::error::Error for DecodeError {}

/// New files use what `mstsc` writes: UTF-16 with a byte order mark, and CRLF.
impl Default for RdpFile {
    fn default() -> Self {
        Self {
            encoding: Encoding::Utf16Le,
            newline: "\r\n",
            ends_with_newline: true,
            lines: Vec::new(),
        }
    }
}

impl RdpFile {
    pub fn parse(bytes: &[u8]) -> Result<Self, DecodeError> {
        let utf16 = |body: &[u8], read: fn([u8; 2]) -> u16| {
            if body.len() % 2 != 0 {
                return Err(DecodeError);
            }
            let units: Vec<u16> = body
                .chunks_exact(2)
                .map(|pair| read([pair[0], pair[1]]))
                .collect();
            String::from_utf16(&units).map_err(|_| DecodeError)
        };
        let (encoding, text) = match bytes {
            [0xff, 0xfe, body @ ..] => (Encoding::Utf16Le, utf16(body, u16::from_le_bytes)?),
            [0xfe, 0xff, body @ ..] => (Encoding::Utf16Be, utf16(body, u16::from_be_bytes)?),
            _ => {
                let (bom, body) = match bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
                    Some(body) => (true, body),
                    None => (false, bytes),
                };
                let text = std::str::from_utf8(body).map_err(|_| DecodeError)?;
                (Encoding::Utf8 { bom }, text.to_owned())
            }
        };
        // A file that mixes endings keeps its stray carriage returns inside the raw lines.
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let ends_with_newline = text.ends_with(newline);
        let body = text.strip_suffix(newline).unwrap_or(&text);
        let lines = if text.is_empty() {
            Vec::new()
        } else {
            body.split(newline)
                .map(|raw| Line {
                    raw: Some(raw.to_owned()),
                    entry: parse_line(raw),
                })
                .collect()
        };
        Ok(Self {
            encoding,
            newline,
            ends_with_newline,
            lines,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut text = String::new();
        for (index, line) in self.lines.iter().enumerate() {
            if index != 0 {
                text.push_str(self.newline);
            }
            match (&line.raw, &line.entry) {
                (Some(raw), _) => text.push_str(raw),
                (None, Some((key, Value::Int(value)))) => {
                    text.push_str(&format!("{key}:i:{value}"))
                }
                (None, Some((key, Value::Str(value)))) => {
                    text.push_str(&format!("{key}:s:{value}"))
                }
                (None, Some((key, Value::Binary(value)))) => {
                    text.push_str(&format!("{key}:b:{value}"))
                }
                (None, None) => {}
            }
        }
        if self.ends_with_newline {
            text.push_str(self.newline);
        }
        match self.encoding {
            Encoding::Utf8 { bom } => [
                if bom { &b"\xef\xbb\xbf"[..] } else { b"" },
                text.as_bytes(),
            ]
            .concat(),
            Encoding::Utf16Le => [0xfeff]
                .into_iter()
                .chain(text.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect(),
            Encoding::Utf16Be => [0xfeff]
                .into_iter()
                .chain(text.encode_utf16())
                .flat_map(u16::to_be_bytes)
                .collect(),
        }
    }

    /// Looks a key up without regard to case. The last line wins when a key repeats.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries()
            .filter(|(name, _)| name.eq_ignore_ascii_case(key))
            .last()
            .map(|(_, value)| value)
    }

    /// Replaces the key where it stands, or appends it. Line breaks in `value` are dropped, because
    /// they would add lines to the file.
    pub fn set(&mut self, key: &str, value: Value) {
        if self.get(key) == Some(&value) {
            return;
        }
        let value = match value {
            Value::Str(text) => Value::Str(text.replace(['\r', '\n'], "")),
            value => value,
        };
        let same = |line: &&mut Line| {
            line.entry
                .as_ref()
                .is_some_and(|(name, _)| name.eq_ignore_ascii_case(key))
        };
        match self.lines.iter_mut().rev().find(same) {
            Some(line) => {
                line.raw = None;
                line.entry.as_mut().expect("matched on its entry").1 = value;
            }
            None => self.lines.push(Line {
                raw: None,
                entry: Some((key.to_owned(), value)),
            }),
        }
    }

    pub fn remove(&mut self, key: &str) {
        self.lines.retain(|line| {
            !line
                .entry
                .as_ref()
                .is_some_and(|(name, _)| name.eq_ignore_ascii_case(key))
        });
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.lines.iter().filter_map(|line| {
            line.entry
                .as_ref()
                .map(|(key, value)| (key.as_str(), value))
        })
    }
}

fn parse_line(line: &str) -> Option<(String, Value)> {
    let mut parts = line.splitn(3, ':');
    let (key, kind, value) = (parts.next()?.trim(), parts.next()?, parts.next()?);
    let value = match kind {
        "i" | "I" => Value::Int(value.trim().parse().ok()?),
        "s" | "S" => Value::Str(value.trim_end_matches('\r').to_owned()),
        "b" | "B" => Value::Binary(value.trim().to_owned()),
        _ => return None,
    };
    (!key.is_empty()).then(|| (key.to_owned(), value))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "screen mode id:i:2\r\nfull address:s:pc:3390\r\npassword 51:b:0A0b\r\nodd line\r\n\r\nx:q:1\r\nport:i: 07\r\n";

    fn utf16(text: &str) -> Vec<u8> {
        std::iter::once(0xfeff)
            .chain(text.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    #[test]
    fn unchanged_files_round_trip_in_every_encoding() {
        let be: Vec<u8> = std::iter::once(0xfeff)
            .chain(SAMPLE.encode_utf16())
            .flat_map(u16::to_be_bytes)
            .collect();
        for bytes in [
            utf16(SAMPLE),
            be,
            SAMPLE.as_bytes().to_vec(),
            format!("\u{feff}{SAMPLE}").into_bytes(),
            SAMPLE.replace("\r\n", "\n").into_bytes(),
            b"a:i:1\r\nb:i:2\nc:i:3".to_vec(),
            b"\r\n".to_vec(),
            vec![],
            utf16(""),
        ] {
            assert_eq!(RdpFile::parse(&bytes).unwrap().to_bytes(), bytes);
        }
    }

    #[test]
    fn reads_each_type_without_regard_to_key_case() {
        let file = RdpFile::parse(&utf16(SAMPLE)).unwrap();
        assert_eq!(file.get("Screen Mode ID"), Some(&Value::Int(2)));
        assert_eq!(
            file.get("FULL ADDRESS"),
            Some(&Value::Str("pc:3390".into()))
        );
        assert_eq!(file.get("password 51"), Some(&Value::Binary("0A0b".into())));
        assert_eq!(file.get("port"), Some(&Value::Int(7)));
        assert_eq!(file.get("x"), None);
    }

    #[test]
    fn a_change_touches_only_its_own_line() {
        let mut file = RdpFile::parse(&utf16(SAMPLE)).unwrap();
        file.set("port", Value::Int(7));
        assert_eq!(file.to_bytes(), utf16(SAMPLE));
        file.set("SCREEN MODE ID", Value::Int(1));
        file.set("username", Value::Str("me\r\nfull address:s:evil".into()));
        let expected = SAMPLE.replace("id:i:2", "id:i:1") + "username:s:mefull address:s:evil\r\n";
        assert_eq!(file.to_bytes(), utf16(&expected));
    }

    #[test]
    fn rejects_bytes_that_are_not_text() {
        for bytes in [
            &[0xff, 0xfe, 0x00][..],
            &[0xff, 0xfe, 0x00, 0xd8],
            &[0x80, 0x81],
        ] {
            assert_eq!(RdpFile::parse(bytes), Err(DecodeError));
        }
    }

    /// A cheap fuzz: damaged input must neither panic nor change on the way through.
    #[test]
    fn damaged_files_never_panic() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..20_000 {
            let mut bytes = utf16(SAMPLE);
            for _ in 0..4 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let at = seed as usize % bytes.len();
                bytes[at] = (seed >> 32) as u8;
            }
            if let Ok(file) = RdpFile::parse(&bytes) {
                assert_eq!(file.to_bytes(), bytes);
            }
        }
    }
}
