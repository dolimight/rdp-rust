//! Only the detached signature authorizes an installer. GitHub supplies discovery and transport.
use anyhow::{Context, Result, bail, ensure};
use ring::signature::{ED25519, UnparsedPublicKey};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Mutex, OnceLock},
    time::Duration,
};

const KEY: &[u8; 32] = include_bytes!("public.ed25519");
const MAX: u64 = 256 * 1024 * 1024;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    prerelease: bool,
    draft: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Manifest {
    schema: u32,
    channel: String,
    pub version: String,
    target: String,
    asset: String,
    size: u64,
    sha256: String,
    pub notes: String,
    commit: String,
}

#[derive(Clone)]
pub struct Candidate {
    pub manifest: Manifest,
    asset_id: u64,
    json: Vec<u8>,
    sig: Vec<u8>,
}

fn valid_version(s: &str, channel: &str) -> Option<Version> {
    let version = Version::parse(s).ok()?;
    if !version.build.is_empty() {
        return None;
    }
    let parts: Vec<_> = version.pre.as_str().split('.').collect();
    let valid = match channel {
        "stable" => version.pre.is_empty(),
        "nightly" => {
            matches!(parts.as_slice(),["nightly",date,n] if date.len()==8 && date.parse::<u32>().is_ok() && n.parse::<u64>().is_ok())
        }
        _ => false,
    };
    valid.then_some(version)
}

fn authenticate(
    json: &[u8],
    sig: &[u8],
    key: &[u8],
    channel: &str,
    current: &Version,
) -> Result<Manifest> {
    ensure!(
        json.len() <= 65536
            && UnparsedPublicKey::new(&ED25519, key)
                .verify(json, sig)
                .is_ok(),
        "Update signature rejected"
    );
    let m: Manifest = serde_json::from_slice(json)?;
    ensure!(
        m.schema == 1
            && m.target == "windows-x64"
            && m.channel == channel
            && valid_version(&m.version, channel).is_some_and(|v| v > *current),
        "Incompatible or outdated release"
    );
    ensure!(
        m.asset == format!("rdp-rust-{}-setup.exe", m.version)
            && (1..=MAX).contains(&m.size)
            && m.sha256.len() == 64
            && m.commit.len() == 40
            && m.commit.bytes().all(|b| b.is_ascii_hexdigit())
            && m.notes.len() <= 24000,
        "Invalid release metadata"
    );
    Ok(m)
}

fn github() -> Result<PathBuf> {
    // Never resolve executable names relative to a downloaded .rdp file.
    let mut paths = Vec::new();
    if let Some(root) = std::env::var_os("ProgramFiles") {
        paths.push(PathBuf::from(root).join("GitHub CLI"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        paths.extend(std::env::split_paths(&path).filter(|p| p.is_absolute()));
    }
    paths
        .into_iter()
        .map(|p| p.join("gh.exe"))
        .find(|p| p.is_file())
        .context("Install GitHub CLI and run gh auth login to access private updates")
}

// Probe only the fixed repository anonymously. The CLI is a fallback for private
// releases when the anonymous collection itself is hidden by GitHub.
const INDEX: &str = "repos/dolimight/rdp-rust/releases?per_page=30";

fn approved_host(host: &str) -> bool {
    matches!(
        host,
        "api.github.com"
            | "github.com"
            | "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com"
    )
}
fn copy_bounded(
    mut source: impl Read,
    limit: u64,
    mut write: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let mut buf = [0; 65536];
    let mut total = 0;
    loop {
        let n = source.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        total += n as u64;
        ensure!(total <= limit, "Update exceeds the expected size");
        write(&buf[..n])?;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CachedPage {
    etag: String,
    body: Vec<u8>,
}

#[derive(Default)]
struct EtagCache {
    entries: HashMap<String, CachedPage>,
}

impl EtagCache {
    fn etag(&self, endpoint: &str) -> Option<String> {
        self.entries.get(endpoint).map(|entry| entry.etag.clone())
    }

    fn body(&self, endpoint: &str) -> Option<Vec<u8>> {
        self.entries.get(endpoint).map(|entry| entry.body.clone())
    }

    fn store(&mut self, endpoint: &str, etag: String, body: Vec<u8>) {
        if !etag.is_empty() {
            self.entries
                .insert(endpoint.to_owned(), CachedPage { etag, body });
        }
    }
}

fn etag_cache() -> &'static Mutex<EtagCache> {
    static CACHE: OnceLock<Mutex<EtagCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(EtagCache::default()))
}

fn build_client(limit: u64) -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .https_only(true)
        .user_agent(concat!("rdp-rust/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(if limit > 8_000_000 {
            600
        } else {
            45
        }))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() < 5
                && url.scheme() == "https"
                && url.port_or_known_default() == Some(443)
                && url.host_str().is_some_and(approved_host)
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()?)
}

fn request(
    endpoint: &str,
    binary: bool,
    limit: u64,
    mut write: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let client = build_client(limit)?;
    let response = client
        .get(format!("https://api.github.com/{endpoint}"))
        .header(
            "Accept",
            if binary {
                "application/octet-stream"
            } else {
                "application/vnd.github+json"
            },
        )
        .send()
        .context("Could not reach GitHub. Check your connection and try again")?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        if endpoint == INDEX || binary || endpoint.ends_with("/latest") {
            return private_request(endpoint, binary, limit, write);
        }
        bail!("No published Stable version yet")
    }
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "GitHub returned HTTP {}. Try again later",
        response.status().as_u16()
    );
    ensure!(
        response.content_length().is_none_or(|n| n <= limit),
        "Update exceeds the expected size"
    );
    copy_bounded(response, limit, &mut write)
}

/// Fetches a JSON GitHub API endpoint using `If-None-Match` so unchanged `304 Not Modified`
/// responses reuse the cached payload and do not count against GitHub's 60 req/hr IP limit.
fn bytes_cached(endpoint: &str, limit: u64) -> Result<Vec<u8>> {
    let cached_etag = etag_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.etag(endpoint));
    let client = build_client(limit)?;
    let mut req = client
        .get(format!("https://api.github.com/{endpoint}"))
        .header("Accept", "application/vnd.github+json");
    if let Some(etag) = cached_etag.as_deref() {
        req = req.header("If-None-Match", etag);
    }
    let response = req
        .send()
        .context("Could not reach GitHub. Check your connection and try again")?;
    if response.status() == reqwest::StatusCode::NOT_MODIFIED
        && let Some(body) = etag_cache()
            .lock()
            .ok()
            .and_then(|cache| cache.body(endpoint))
    {
        return Ok(body);
    }
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        if endpoint == INDEX || endpoint.ends_with("/latest") {
            let mut data = Vec::new();
            private_request(endpoint, false, limit, |buf| {
                data.extend_from_slice(buf);
                Ok(())
            })?;
            return Ok(data);
        }
        bail!("No published Stable version yet")
    }
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "GitHub returned HTTP {}. Try again later",
        response.status().as_u16()
    );
    ensure!(
        response.content_length().is_none_or(|n| n <= limit),
        "Update exceeds the expected size"
    );
    let etag = response
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let mut data = Vec::new();
    copy_bounded(response, limit, |buf| {
        data.extend_from_slice(buf);
        Ok(())
    })?;
    if let Some(etag) = etag
        && let Ok(mut cache) = etag_cache().lock()
    {
        cache.store(endpoint, etag, data.clone());
    }
    Ok(data)
}

// Kill stalled downloads, including a CLI waiting indefinitely for authentication.
fn private_request(
    endpoint: &str,
    binary: bool,
    limit: u64,
    mut write: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let mut cmd = Command::new(github()?);
    cmd.creation_flags(0x08000000)
        .current_dir(std::env::temp_dir())
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .args(["api", "--hostname", "github.com", endpoint]);
    if binary {
        cmd.args(["-H", "Accept: application/octet-stream"]);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut reader = child.stdout.take().unwrap();
    let (done, wait) = std::sync::mpsc::channel();
    let watchdog = std::thread::spawn(move || {
        if wait.recv_timeout(Duration::from_secs(if limit > 8_000_000 {
            600
        } else {
            45
        })) != Ok(true)
        {
            let _ = child.kill();
        }
        child.wait()
    });
    let result = copy_bounded(&mut reader, limit, &mut write);
    drop(reader);
    let _ = done.send(result.is_ok());
    let status = watchdog
        .join()
        .map_err(|_| anyhow::anyhow!("Update request interrupted"))??;
    result?;
    ensure!(
        status.success(),
        "Check your connection and GitHub CLI access to dolimight/rdp-rust (gh auth login)"
    );
    Ok(())
}

fn asset(id: u64) -> String {
    format!("repos/dolimight/rdp-rust/releases/assets/{id}")
}
fn bytes(endpoint: &str, binary: bool, limit: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    request(endpoint, binary, limit, |buf| {
        data.extend_from_slice(buf);
        Ok(())
    })?;
    Ok(data)
}

fn current() -> Version {
    Version::parse(VERSION).unwrap()
}
pub fn check(channel: &str) -> Result<Option<Candidate>> {
    let mut releases = vec![];
    // Stable has its own endpoint so frequent nightlies cannot push it off the first page.
    let page = bytes_cached(INDEX, 8_000_000)?;
    releases.extend(serde_json::from_slice::<Vec<Release>>(&page)?);
    if channel == "stable"
        && releases.len() == 30
        && !releases.iter().any(|r| !r.draft && !r.prerelease)
    {
        releases.push(serde_json::from_slice(&bytes_cached(
            "repos/dolimight/rdp-rust/releases/latest",
            1024 * 1024,
        )?)?);
    }
    let latest = releases
        .into_iter()
        .filter(|r| !r.draft && r.prerelease == (channel == "nightly"))
        .filter_map(|r| Some((valid_version(r.tag_name.strip_prefix('v')?, channel)?, r)))
        .filter(|(v, _)| v > &current())
        .max_by(|a, b| a.0.cmp(&b.0));
    let Some((v, r)) = latest else {
        return Ok(None);
    };
    let find = |name: &str| {
        r.assets
            .iter()
            .find(|a| a.name == name)
            .context("Release is missing a required file")
    };
    let json = bytes(&asset(find(&format!("{channel}.json"))?.id), true, 65536)?;
    let sig = bytes(&asset(find(&format!("{channel}.sig"))?.id), true, 64)?;
    let manifest = authenticate(&json, &sig, KEY, channel, &current())?;
    let file = find(&manifest.asset)?;
    ensure!(
        manifest.version == v.to_string() && file.size == manifest.size,
        "Release and signed manifest disagree"
    );
    Ok(Some(Candidate {
        manifest,
        asset_id: file.id,
        json,
        sig,
    }))
}

fn verify(mut input: impl Read, m: &Manifest) -> Result<()> {
    let mut hash = Sha256::new();
    let len = std::io::copy(&mut input.by_ref().take(m.size + 1), &mut hash)?;
    ensure!(
        len == m.size && format!("{:x}", hash.finalize()) == m.sha256,
        "Installer verification failed"
    );
    Ok(())
}

pub fn stage(dir: &Path, c: &Candidate, mut progress: impl FnMut(u8)) -> Result<()> {
    let temp = tempfile::tempdir_in(dir)?;
    let name = temp.path().join("setup.exe");
    let mut output = File::create(&name)?;
    let mut n = 0;
    request(&asset(c.asset_id), true, c.manifest.size, |buf| {
        output.write_all(buf)?;
        n += buf.len() as u64;
        progress((100 * n / c.manifest.size) as u8);
        Ok(())
    })?;
    output.sync_all()?;
    drop(output);
    verify(File::open(name)?, &c.manifest)?;
    std::fs::write(temp.path().join("release.json"), &c.json)?;
    std::fs::write(temp.path().join("release.sig"), &c.sig)?;
    let ready = dir.join("ready");
    if ready.exists() {
        std::fs::remove_dir_all(&ready)?;
    }
    std::fs::rename(temp.path(), ready)?;
    Ok(())
}

pub fn verified(dir: &Path, channel: &str) -> Result<(Manifest, File)> {
    use std::os::windows::fs::OpenOptionsExt;
    let ready = dir.join("ready");
    let bounded = |name: &str, n: u64| -> Result<Vec<u8>> {
        let file = File::open(ready.join(name))?;
        if file.metadata()?.len() > n {
            bail!("Invalid staged update")
        }
        let mut bytes = Vec::new();
        file.take(n).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let m = authenticate(
        &bounded("release.json", 65536)?,
        &bounded("release.sig", 64)?,
        KEY,
        channel,
        &current(),
    )?;
    // Deny writes and deletion between verification and process creation.
    let file = File::options()
        .read(true)
        .share_mode(1)
        .open(ready.join("setup.exe"))?;
    verify(&file, &m)?;
    Ok((m, file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    #[ignore = "requires access to a published Nightly newer than this checkout"]
    fn live_nightly_download() -> Result<()> {
        let update = check("nightly")?.context("No newer Nightly available")?;
        let dir = tempfile::tempdir()?;
        let mut progress = 0;
        stage(dir.path(), &update, |n| progress = n)?;
        assert_eq!(progress, 100);
        let (manifest, _file) = verified(dir.path(), "nightly")?;
        assert_eq!(manifest.version, update.manifest.version);
        assert_eq!(manifest.commit, update.manifest.commit);
        println!("Verified {} at {}", manifest.version, manifest.commit);
        Ok(())
    }

    #[test]
    fn public_download_limits_and_redirects() {
        assert!(approved_host("release-assets.githubusercontent.com"));
        assert!(!approved_host("github.com.example.com"));
        assert!(!approved_host("example.org"));
        let mut dest = vec![];
        copy_bounded(&b"test"[..], 4, |chunk| {
            dest.extend_from_slice(chunk);
            Ok(())
        })
        .unwrap();
        assert_eq!(dest, b"test");
        assert!(copy_bounded(&b"overflow"[..], 4, |_| Ok(())).is_err());
    }

    #[test]
    fn tracks_are_separate_and_ordered_numerically() {
        let nightly = |s| valid_version(s, "nightly").unwrap();
        assert!(nightly("0.2.0-nightly.20261215.10") > nightly("0.2.0-nightly.20261215.9"));
        assert!(Version::new(0, 2, 0) > nightly("0.2.0-nightly.20261215.10"));
        assert!(valid_version("0.2.0", "nightly").is_none());
        assert!(valid_version("0.2.0-nightly.20261215.1", "stable").is_none());
        assert!(valid_version("0.2.0-rc.1", "nightly").is_none());
    }

    #[test]
    fn signed_metadata_rejects_tampering_replay_and_other_targets() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap();
        let public = pair.public_key().as_ref();
        let data = b"payload";
        let mut m = serde_json::json!({"version":"0.2.0","asset":"rdp-rust-0.2.0-setup.exe","size":7,"schema":1,"channel":"stable","commit":"a".repeat(40),"notes":"example","target":"windows-x64","sha256":format!("{:x}",Sha256::digest(data))});
        let json = serde_json::to_vec(&m).unwrap();
        let signature = pair.sign(&json);
        let sig = signature.as_ref();
        let current = Version::new(0, 1, 0);
        let release = authenticate(&json, sig, public, "stable", &current).unwrap();
        assert!(verify(&data[..], &release).is_ok());
        assert!(verify(&b"payloae"[..], &release).is_err());
        assert!(verify(&data[..5], &release).is_err());
        assert!(verify(&b"payload!"[..], &release).is_err());
        assert!(authenticate(&json, sig, KEY, "stable", &current).is_err());
        assert!(authenticate(&json, sig, public, "nightly", &current).is_err());
        assert!(authenticate(&json, sig, public, "stable", &Version::new(0, 2, 0)).is_err());
        assert!(authenticate(&json, sig, public, "stable", &Version::new(0, 3, 0)).is_err());
        for (key, value) in [
            ("asset", "../setup.exe"),
            ("target", "linux-x64"),
            ("channel", "nightly"),
        ] {
            let prev = m[key].take();
            m[key] = value.into();
            let other = serde_json::to_vec(&m).unwrap();
            assert!(authenticate(&other, sig, public, "stable", &current).is_err());
            assert!(
                authenticate(
                    &other,
                    pair.sign(&other).as_ref(),
                    public,
                    "stable",
                    &current
                )
                .is_err()
            );
            m[key] = prev;
        }
    }

    #[test]
    fn etag_cache_stores_and_updates_entries() {
        let mut cache = EtagCache::default();
        assert!(cache.etag(INDEX).is_none());
        assert!(cache.body(INDEX).is_none());

        cache.store(INDEX, String::new(), b"ignored".to_vec());
        assert!(cache.etag(INDEX).is_none());

        cache.store(
            INDEX,
            "W/\"v1\"".into(),
            b"[{\"tag_name\":\"v0.2.4\"}]".to_vec(),
        );
        assert_eq!(cache.etag(INDEX).as_deref(), Some("W/\"v1\""));
        assert_eq!(
            cache.body(INDEX).as_deref(),
            Some(&b"[{\"tag_name\":\"v0.2.4\"}]"[..])
        );

        cache.store(
            INDEX,
            "W/\"v2\"".into(),
            b"[{\"tag_name\":\"v0.2.5\"}]".to_vec(),
        );
        assert_eq!(cache.etag(INDEX).as_deref(), Some("W/\"v2\""));
        assert_eq!(
            cache.body(INDEX).as_deref(),
            Some(&b"[{\"tag_name\":\"v0.2.5\"}]"[..])
        );
    }
}
