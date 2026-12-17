//! Named connection profiles (bookmarks with groups, search and full `.rdp` settings).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context as _;
use rdp_rust_core::rdp_file::RdpFile;
use rdp_rust_core::settings::Settings;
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
    }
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
        let id = match existing_id {
            Some(id) if !id.is_empty() => id.to_owned(),
            _ => unique_id(&display_name, &profiles),
        };
        let now = now_secs();
        let profile = Profile {
            id: id.clone(),
            name: display_name,
            group: group.trim().to_owned(),
            address,
            username: settings.text("username").trim().to_owned(),
            gateway: settings.text("gatewayhostname").trim().to_owned(),
            last_used: now,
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

    pub fn load_settings(&self, id: &str) -> anyhow::Result<Settings> {
        let path = self.rdp_path(id);
        let bytes =
            std::fs::read(&path).with_context(|| format!("{} cannot be read", path.display()))?;
        let file = RdpFile::parse(&bytes)
            .map_err(|_| anyhow::anyhow!("Profile {} is damaged", path.display()))?;
        Ok(Settings { file })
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
    fn saves_loads_searches_and_deletes_profiles() {
        let dir = std::env::temp_dir().join(format!("rdp-rust-profiles-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = ProfileStore::new(dir.clone());

        let mut settings = Settings::default();
        settings.set_text("full address", "studio.example.com:3390");
        settings.set_text("username", "CORP\\alex");
        settings.set_int("use multimon", 1);

        let saved = store
            .save(None, "Studio Workstation", "Work", &settings)
            .unwrap();
        assert_eq!(saved.id, "studio-workstation");
        assert!(saved.matches("work"));
        assert!(saved.matches("alex"));
        assert!(!saved.matches("home"));

        let loaded = store.load_settings(&saved.id).unwrap();
        assert_eq!(loaded.text("full address"), "studio.example.com:3390");
        assert!(loaded.flag("use multimon"));
        assert_eq!(store.list().len(), 1);

        store.delete(&saved.id).unwrap();
        assert!(store.list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
