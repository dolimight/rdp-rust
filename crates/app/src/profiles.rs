//! Named connection profiles (bookmarks with groups, search, thumbnails and full `.rdp` settings).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context as _;
use rdp_rust_core::rdp_file::RdpFile;
use rdp_rust_core::settings::{Gateway, Settings};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub group: String,
    pub address: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub gateway: String,
    #[serde(default)]
    pub last_used: u64,
    #[serde(default)]
    pub badges: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub mac_address: String,
}

impl Profile {
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return true;
        }
        [
            &self.name,
            &self.group,
            &self.address,
            &self.username,
            &self.gateway,
            &self.notes,
            &self.mac_address,
        ]
        .iter()
        .any(|field| field.to_ascii_lowercase().contains(&q))
            || self
                .badges
                .iter()
                .any(|badge| badge.to_ascii_lowercase().contains(&q))
    }
}

/// Computes short feature badges shown on Home Screen computer cards.
pub fn badges_from_settings(settings: &Settings) -> Vec<String> {
    let mut badges = Vec::new();
    if settings.flag("use multimon") {
        badges.push("Multi-Mon".into());
    } else if settings.flag("span monitors") {
        badges.push("Span".into());
    }
    if settings.gateway() != Gateway::Never && settings.gateway_address().is_some() {
        badges.push("Gateway".into());
    }
    if !settings.text("vmconnect").trim().is_empty() {
        badges.push("VMConnect".into());
    }
    if settings.flag("remote guard") {
        badges.push("Remote Guard".into());
    }
    if settings.flag("smart sizing") {
        badges.push("Smart Size".into());
    }
    if settings.flag("use udp transport") {
        badges.push("UDP".into());
    }
    if badges.is_empty() && settings.int("screen mode id") == 2 {
        badges.push("Full Screen".into());
    }
    badges.truncate(3);
    badges
}

/// Formats a Unix timestamp as a compact human-friendly relative time string.
pub fn format_last_used(last_used: u64) -> String {
    format_last_used_from(last_used, now_secs())
}

fn format_last_used_from(last_used: u64, now: u64) -> String {
    if last_used == 0 {
        return "Never".into();
    }
    let elapsed = now.saturating_sub(last_used);
    if elapsed < 60 {
        "Just now".into()
    } else if elapsed < 3600 {
        format!("{}m ago", elapsed / 60)
    } else if elapsed < 86_400 {
        format!("{}h ago", elapsed / 3600)
    } else if elapsed < 172_800 {
        "Yesterday".into()
    } else if elapsed < 604_800 {
        format!("{}d ago", elapsed / 86_400)
    } else {
        format!("{}w ago", elapsed / 604_800)
    }
}

/// Returns unique non-empty group names sorted alphabetically with their computer counts.
pub fn group_counts(profiles: &[Profile]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for profile in profiles {
        let group = profile.group.trim();
        if !group.is_empty() {
            *counts.entry(group.to_owned()).or_default() += 1;
        }
    }
    counts.into_iter().collect()
}

pub struct ProfileStore {
    dir: PathBuf,
}

impl ProfileStore {
    pub fn open_default() -> Self {
        Self::new(crate::win::data_directory().join("profiles"))
    }

    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn index_path(&self) -> PathBuf {
        self.dir.join("index.json")
    }

    fn rdp_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.rdp"))
    }

    pub fn thumbnail_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.bmp"))
    }

    pub fn list(&self) -> Vec<Profile> {
        let Ok(bytes) = std::fs::read(self.index_path()) else {
            return Vec::new();
        };
        let mut profiles: Vec<Profile> = serde_json::from_slice(&bytes).unwrap_or_default();
        profiles.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.last_used.cmp(&a.last_used))
                .then_with(|| {
                    a.group
                        .to_ascii_lowercase()
                        .cmp(&b.group.to_ascii_lowercase())
                })
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
        });
        profiles
    }

    pub fn find(&self, id: &str) -> Option<Profile> {
        self.list().into_iter().find(|p| p.id == id)
    }

    #[cfg(test)]
    pub fn save(
        &self,
        existing_id: Option<&str>,
        name: &str,
        group: &str,
        settings: &Settings,
    ) -> anyhow::Result<Profile> {
        let existing = existing_id.and_then(|id| self.find(id));
        let notes = existing
            .as_ref()
            .map(|p| p.notes.as_str())
            .unwrap_or_default();
        let mac = existing
            .as_ref()
            .map(|p| p.mac_address.as_str())
            .unwrap_or_default();
        let pinned = existing.as_ref().map(|p| p.pinned);
        self.save_with_meta(existing_id, name, group, notes, mac, pinned, settings)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_with_meta(
        &self,
        existing_id: Option<&str>,
        name: &str,
        group: &str,
        notes: &str,
        mac_address: &str,
        pinned: Option<bool>,
        settings: &Settings,
    ) -> anyhow::Result<Profile> {
        std::fs::create_dir_all(&self.dir)?;
        let address = settings.text("full address").trim().to_owned();
        anyhow::ensure!(
            !address.is_empty(),
            "Enter a computer address before saving a profile."
        );
        let display_name = match name.trim() {
            "" => address.clone(),
            n => n.to_owned(),
        };
        let mut profiles = self.list();
        let existing = existing_id.and_then(|id| profiles.iter().find(|p| p.id == id));
        let existing_last_used = existing.map(|p| p.last_used);
        let existing_pinned = existing.map(|p| p.pinned).unwrap_or(false);
        let id = match existing_id {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => unique_id(&display_name, &profiles),
        };
        let profile = Profile {
            id: id.clone(),
            name: display_name,
            group: group.trim().to_owned(),
            address,
            username: settings.text("username").trim().to_owned(),
            gateway: settings.text("gatewayhostname").trim().to_owned(),
            last_used: existing_last_used.unwrap_or(0),
            badges: badges_from_settings(settings),
            pinned: pinned.unwrap_or(existing_pinned),
            notes: notes.trim().to_owned(),
            mac_address: mac_address.trim().to_owned(),
        };
        atomic_write(&self.rdp_path(&id), &settings.file.to_bytes())?;
        if let Some(slot) = profiles.iter_mut().find(|p| p.id == id) {
            *slot = profile.clone();
        } else {
            profiles.push(profile.clone());
        }
        self.write_index(&profiles)?;
        Ok(profile)
    }

    pub fn toggle_pin(&self, id: &str) -> anyhow::Result<bool> {
        let mut profiles = self.list();
        let slot = profiles
            .iter_mut()
            .find(|p| p.id == id)
            .context("Profile was not found")?;
        slot.pinned = !slot.pinned;
        let pinned = slot.pinned;
        self.write_index(&profiles)?;
        Ok(pinned)
    }

    pub fn duplicate(&self, id: &str) -> anyhow::Result<Profile> {
        let profiles = self.list();
        let source = profiles
            .iter()
            .find(|p| p.id == id)
            .context("Profile was not found")?
            .clone();
        let settings = self.load_settings(id)?;
        let copy_name = format!("{} (Copy)", source.name);
        self.save_with_meta(
            None,
            &copy_name,
            &source.group,
            &source.notes,
            &source.mac_address,
            Some(false),
            &settings,
        )
    }

    /// Imports every valid `.rdp` file inside `folder` into `group` (defaulting to the folder's
    /// name when `group` is blank). Returns the number of imported profiles.
    pub fn import_rdp_folder(&self, folder: &Path, group: &str) -> anyhow::Result<usize> {
        let mut paths = Vec::new();
        for entry in std::fs::read_dir(folder)
            .with_context(|| format!("{} cannot be read", folder.display()))?
        {
            let entry = entry?;
            let path = entry.path();
            if path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("rdp"))
            {
                paths.push(path);
            }
        }
        paths.sort();
        let default_group = if group.trim().is_empty() {
            folder
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .trim()
                .to_owned()
        } else {
            group.trim().to_owned()
        };
        let mut imported = 0usize;
        for path in paths {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Ok(mut file) = RdpFile::parse(&bytes) else {
                continue;
            };
            file.remove("password 51");
            let settings = Settings { file };
            if settings.text("full address").trim().is_empty() {
                continue;
            }
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .trim();
            if self
                .save_with_meta(None, name, &default_group, "", "", Some(false), &settings)
                .is_ok()
            {
                imported += 1;
            }
        }
        Ok(imported)
    }

    /// Exports the saved computer library to a single portable JSON file (excluding passwords and
    /// Windows Credential Manager secrets). Returns the number of exported profiles.
    pub fn export_backup(&self, path: &Path) -> anyhow::Result<usize> {
        let profiles = self.list();
        let mut entries = Vec::with_capacity(profiles.len());
        for profile in &profiles {
            let Ok(mut settings) = self.load_settings(&profile.id) else {
                continue;
            };
            settings.file.remove("password 51");
            let rdp = decode_rdp_utf8(&settings.file);
            entries.push(BackupProfile {
                name: profile.name.clone(),
                group: profile.group.clone(),
                pinned: profile.pinned,
                notes: profile.notes.clone(),
                mac_address: profile.mac_address.clone(),
                rdp,
            });
        }
        let bundle = LibraryBackup {
            version: BACKUP_VERSION,
            profiles: entries,
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(&bundle)?;
        atomic_write(path, &bytes)?;
        Ok(bundle.profiles.len())
    }

    /// Imports computers from a portable JSON backup created by [`Self::export_backup`].
    /// Returns the number of imported profiles.
    pub fn import_backup(&self, path: &Path) -> anyhow::Result<usize> {
        let bytes =
            std::fs::read(path).with_context(|| format!("{} cannot be read", path.display()))?;
        let bundle: LibraryBackup = serde_json::from_slice(&bytes)
            .with_context(|| format!("{} is not a valid library backup", path.display()))?;
        anyhow::ensure!(
            bundle.version == BACKUP_VERSION,
            "Unsupported backup format version {}.",
            bundle.version
        );
        let mut imported = 0usize;
        for entry in bundle.profiles {
            let Ok(mut file) = RdpFile::parse(entry.rdp.as_bytes()) else {
                continue;
            };
            file.remove("password 51");
            let settings = Settings { file };
            if settings.text("full address").trim().is_empty() {
                continue;
            }
            if self
                .save_with_meta(
                    None,
                    &entry.name,
                    &entry.group,
                    &entry.notes,
                    &entry.mac_address,
                    Some(entry.pinned),
                    &settings,
                )
                .is_ok()
            {
                imported += 1;
            }
        }
        Ok(imported)
    }

    pub fn load_settings(&self, id: &str) -> anyhow::Result<Settings> {
        let path = self.rdp_path(id);
        let bytes =
            std::fs::read(&path).with_context(|| format!("{} cannot be read", path.display()))?;
        let file = RdpFile::parse(&bytes)
            .map_err(|_| anyhow::anyhow!("Profile {} is damaged", path.display()))?;
        Ok(Settings { file })
    }

    pub fn load_thumbnail(&self, id: &str) -> Option<Vec<u8>> {
        std::fs::read(self.thumbnail_path(id)).ok()
    }

    pub fn save_thumbnail(&self, id: &str, bmp_bytes: &[u8]) -> anyhow::Result<()> {
        if id.is_empty() || !self.rdp_path(id).exists() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.dir)?;
        atomic_write(&self.thumbnail_path(id), bmp_bytes)
    }

    pub fn touch(&self, id: &str) {
        let mut profiles = self.list();
        if let Some(p) = profiles.iter_mut().find(|p| p.id == id) {
            p.last_used = now_secs();
            let _ = self.write_index(&profiles);
        }
    }

    pub fn delete(&self, id: &str) -> anyhow::Result<()> {
        let mut profiles = self.list();
        profiles.retain(|p| p.id != id);
        let _ = std::fs::remove_file(self.rdp_path(id));
        let _ = std::fs::remove_file(self.thumbnail_path(id));
        self.write_index(&profiles)
    }

    fn write_index(&self, profiles: &[Profile]) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let bytes = serde_json::to_vec_pretty(profiles)?;
        atomic_write(&self.index_path(), &bytes)
    }
}

const BACKUP_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct LibraryBackup {
    version: u32,
    profiles: Vec<BackupProfile>,
}

#[derive(Serialize, Deserialize)]
struct BackupProfile {
    name: String,
    #[serde(default)]
    group: String,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    mac_address: String,
    rdp: String,
}

fn decode_rdp_utf8(file: &RdpFile) -> String {
    let bytes = file.to_bytes();
    match bytes.as_slice() {
        [0xFF, 0xFE, body @ ..] if body.len() % 2 == 0 => {
            let units: Vec<u16> = body
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        [0xFE, 0xFF, body @ ..] if body.len() % 2 == 0 => {
            let units: Vec<u16> = body
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => {
            let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
            String::from_utf8_lossy(body).into_owned()
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn unique_id(name: &str, existing: &[Profile]) -> String {
    let base: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = base.trim_matches('-');
    let stem = if trimmed.is_empty() {
        "profile"
    } else {
        trimmed
    };
    let stem: String = stem.chars().take(32).collect();
    if !existing.iter().any(|p| p.id == stem) {
        return stem;
    }
    for n in 2..10_000u32 {
        let candidate = format!("{stem}-{n}");
        if !existing.iter().any(|p| p.id == candidate) {
            return candidate;
        }
    }
    format!("{stem}-{}", now_secs())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_loads_searches_duplicates_thumbnails_and_deletes_profiles() {
        let dir = std::env::temp_dir().join(format!("rdp-rust-profiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = ProfileStore::new(dir.clone());

        let mut settings = Settings::default();
        settings.set_text("full address", "studio.example.com:3390");
        settings.set_text("username", "CORP\\alex");
        settings.set_int("use multimon", 1);
        settings.set_int("gatewayusagemethod", 1);
        settings.set_text("gatewayhostname", "rdg.example.com");

        let saved = store
            .save(None, "Studio Workstation", "Work", &settings)
            .unwrap();
        assert_eq!(saved.id, "studio-workstation");
        assert!(saved.badges.iter().any(|b| b == "Multi-Mon"));
        assert!(saved.badges.iter().any(|b| b == "Gateway"));
        assert!(saved.matches("work"));
        assert!(saved.matches("alex"));
        assert!(saved.matches("gateway"));
        assert!(!saved.matches("home"));

        store.save_thumbnail(&saved.id, b"BMfake").unwrap();
        assert_eq!(
            store.load_thumbnail(&saved.id).as_deref(),
            Some(&b"BMfake"[..])
        );

        let copy = store.duplicate(&saved.id).unwrap();
        assert_eq!(copy.name, "Studio Workstation (Copy)");
        assert_eq!(copy.group, "Work");
        assert_ne!(copy.id, saved.id);
        assert_eq!(group_counts(&store.list()), vec![("Work".into(), 2)]);

        let loaded = store.load_settings(&saved.id).unwrap();
        assert_eq!(loaded.text("full address"), "studio.example.com:3390");
        assert!(loaded.flag("use multimon"));

        store.delete(&saved.id).unwrap();
        assert!(store.load_thumbnail(&saved.id).is_none());
        store.delete(&copy.id).unwrap();
        assert!(store.list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pins_notes_mac_folder_import_and_backup_roundtrip() {
        let base =
            std::env::temp_dir().join(format!("rdp-rust-profiles-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let store = ProfileStore::new(base.join("store"));

        let mut s1 = Settings::default();
        s1.set_text("full address", "prod-db.internal");
        s1.file.set(
            "password 51",
            rdp_rust_core::rdp_file::Value::Binary("DEADBEEF".into()),
        );
        let p1 = store
            .save_with_meta(
                None,
                "Prod DB",
                "Work",
                "Needs VPN",
                "AA:BB:CC:DD:EE:FF",
                Some(false),
                &s1,
            )
            .unwrap();
        assert!(p1.matches("vpn"));
        assert_eq!(p1.mac_address, "AA:BB:CC:DD:EE:FF");

        let mut s2 = Settings::default();
        s2.set_text("full address", "dev-box.local");
        let p2 = store
            .save_with_meta(None, "Dev Box", "Lab", "", "", Some(false), &s2)
            .unwrap();
        store.touch(&p2.id);
        assert_eq!(store.list()[0].id, p2.id);

        // Pinning Prod DB moves it above recently-used Dev Box.
        assert!(store.toggle_pin(&p1.id).unwrap());
        let listed = store.list();
        assert_eq!(listed[0].id, p1.id);
        assert!(listed[0].pinned);

        // Export backup and verify password 51 is stripped.
        let backup_path = base.join("library-backup.json");
        assert_eq!(store.export_backup(&backup_path).unwrap(), 2);
        let backup_text = std::fs::read_to_string(&backup_path).unwrap();
        assert!(!backup_text.contains("DEADBEEF"));
        assert!(!backup_text.contains("password 51"));

        // Import backup into a fresh store.
        let restored = ProfileStore::new(base.join("restored"));
        assert_eq!(restored.import_backup(&backup_path).unwrap(), 2);
        let restored_list = restored.list();
        assert_eq!(restored_list[0].name, "Prod DB");
        assert!(restored_list[0].pinned);
        assert_eq!(restored_list[0].notes, "Needs VPN");
        assert_eq!(restored_list[0].mac_address, "AA:BB:CC:DD:EE:FF");

        // Bulk .rdp folder import.
        let folder = base.join("ServerFarm");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("Web01.rdp"),
            "full address:s:web01.local:3389\r\nusername:s:admin\r\n",
        )
        .unwrap();
        std::fs::write(folder.join("Empty.rdp"), "screen mode id:i:2\r\n").unwrap();
        std::fs::write(folder.join("notes.txt"), "ignored").unwrap();
        assert_eq!(restored.import_rdp_folder(&folder, "").unwrap(), 1);
        let web = restored
            .list()
            .into_iter()
            .find(|p| p.name == "Web01")
            .unwrap();
        assert_eq!(web.group, "ServerFarm");
        assert_eq!(web.address, "web01.local:3389");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn formats_relative_last_used_timestamps() {
        let now = 1_700_000_000;
        assert_eq!(format_last_used_from(0, now), "Never");
        assert_eq!(format_last_used_from(now - 20, now), "Just now");
        assert_eq!(format_last_used_from(now - 300, now), "5m ago");
        assert_eq!(format_last_used_from(now - 7200, now), "2h ago");
        assert_eq!(format_last_used_from(now - 100_000, now), "Yesterday");
        assert_eq!(format_last_used_from(now - 3 * 86_400, now), "3d ago");
        assert_eq!(format_last_used_from(now - 14 * 86_400, now), "2w ago");
    }
}
