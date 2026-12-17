//! Certificates the user has accepted, one `endpoint sha256` pair per line.
//!
//! Only certificates that fail normal validation reach this store. An accepted one is pinned: a
//! different certificate from the same endpoint asks again, with a stronger warning.

use std::{collections::BTreeMap, fs, io, path::PathBuf};

use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Accepted,
    /// Never seen before.
    New,
    /// The endpoint is known, but showed another certificate last time.
    Changed,
}

pub struct TrustStore {
    path: PathBuf,
    pins: BTreeMap<String, String>,
}

pub fn fingerprint(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl TrustStore {
    /// Loads the store. A missing file is an empty store; an unreadable one is an error, so that
    /// damage never passes for "nothing is trusted yet" and then gets overwritten.
    pub fn load(path: PathBuf) -> io::Result<Self> {
        let text = match fs::read_to_string(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            text => text?,
        };
        let pins = text
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect();
        Ok(Self { path, pins })
    }

    pub fn check(&self, endpoint: &str, fingerprint: &str) -> Verdict {
        match self.pins.get(&endpoint.to_lowercase()) {
            Some(known) if known == fingerprint => Verdict::Accepted,
            Some(_) => Verdict::Changed,
            None => Verdict::New,
        }
    }

    pub fn accept(&mut self, endpoint: &str, fingerprint: &str) -> io::Result<()> {
        self.pins.insert(
            endpoint.to_lowercase().replace(char::is_whitespace, ""),
            fingerprint.to_owned(),
        );
        self.save()
    }

    pub fn list(&self) -> Vec<(String, String)> {
        self.pins
            .iter()
            .map(|(endpoint, pin)| (endpoint.clone(), pin.clone()))
            .collect()
    }

    pub fn remove(&mut self, endpoint: &str) -> io::Result<bool> {
        let key = endpoint.to_lowercase().replace(char::is_whitespace, "");
        if self.pins.remove(&key).is_none() {
            return Ok(false);
        }
        self.save()?;
        Ok(true)
    }

    pub fn clear(&mut self) -> io::Result<()> {
        if self.pins.is_empty() {
            return Ok(());
        }
        self.pins.clear();
        self.save()
    }

    fn save(&self) -> io::Result<()> {
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder)?;
        }
        let text: String = self
            .pins
            .iter()
            .map(|(endpoint, pin)| format!("{endpoint} {pin}\n"))
            .collect();
        let temporary = self.path.with_extension("tmp");
        fs::write(&temporary, text)?;
        fs::rename(temporary, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_survive_a_reload_and_notice_changes() {
        let folder = std::env::temp_dir().join(format!("rdp-rust-trust-{}", std::process::id()));
        let path = folder.join("known_hosts");
        let mut store = TrustStore::load(path.clone()).unwrap();
        assert_eq!(store.check("pc:3389", "aa"), Verdict::New);
        store.accept("PC:3389", "aa").unwrap();
        store.accept("gw:443", "bb").unwrap();
        let store = TrustStore::load(path).unwrap();
        assert_eq!(store.check("pc:3389", "aa"), Verdict::Accepted);
        assert_eq!(store.check("Pc:3389", "cc"), Verdict::Changed);
        assert_eq!(store.check("pc:3390", "aa"), Verdict::New);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn fingerprint_is_sha256() {
        assert_eq!(
            fingerprint(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn lists_removes_and_clears_pins() {
        let folder =
            std::env::temp_dir().join(format!("rdp-rust-trust-manage-{}", std::process::id()));
        let path = folder.join("known_hosts");
        let mut store = TrustStore::load(path.clone()).unwrap();
        store.accept("b.example:3389", "22").unwrap();
        store.accept("a.example:3389", "11").unwrap();
        assert_eq!(
            store.list(),
            vec![
                ("a.example:3389".into(), "11".into()),
                ("b.example:3389".into(), "22".into()),
            ]
        );
        assert!(store.remove("A.example:3389").unwrap());
        assert!(!store.remove("missing:3389").unwrap());
        let reloaded = TrustStore::load(path.clone()).unwrap();
        assert_eq!(
            reloaded.list(),
            vec![("b.example:3389".into(), "22".into())]
        );
        store.clear().unwrap();
        assert!(TrustStore::load(path).unwrap().list().is_empty());
        fs::remove_dir_all(folder).unwrap();
    }
}
