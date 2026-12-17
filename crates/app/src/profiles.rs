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
            b.last_used
                .cmp(&a.last_used)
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

    pub fn save(
        &self,
        existing_id: Option<&str>,
        name: &str,
        group: &str,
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
        let existing_last_used = existing_id
            .and_then(|id| profiles.iter().find(|p| p.id == id))
            .map(|p| p.last_used);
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

    pub fn duplicate(&self, id: &str) -> anyhow::Result<Profile> {
        let profiles = self.list();
        let source = profiles
            .iter()
            .find(|p| p.id == id)
            .context("Profile was not found")?
            .clone();
        let settings = self.load_settings(id)?;
        let copy_name = format!("{} (Copy)", source.name);
        self.save(None, &copy_name, &source.group, &settings)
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
