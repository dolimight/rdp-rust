#![windows_subsystem = "windows"]

mod bar;
mod credentials;
mod cursor;
mod dialog;
mod drives;
mod engine;
mod input;
mod launcher;
mod monitors;
mod motion;
mod network;
mod paint;
mod panel;
mod place;
mod pointer;
mod profiles;
mod render;
mod screenshot;
mod session;
mod streams;
mod theme;
mod titlebar;
mod updates;
mod view;
mod win;
mod wol;

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use rdp_rust_core::cli::{Cli, SWITCHES, USAGE};
use rdp_rust_core::rdp_file::RdpFile;
use rdp_rust_core::settings::{Gateway, Settings};
use rdp_rust_core::trust::{TrustStore, Verdict, fingerprint};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Shell::{FOLDERID_Documents, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

use crate::dialog::{Icon, Prompt};

fn main() {
    start_log();
    // SAFETY: the first use of COM on this thread. The clipboard needs it until the process ends.
    if let Err(error) = unsafe { OleInitialize(None) } {
        tracing::warn!(%error, "Unable to initialize OLE");
    }
    if updates::run_helper() || updates::run_background() {
        return;
    }
    let mut open_updates = false;
    let mut connect_profile: Option<String> = None;
    let mut raw_args = std::env::args().skip(1);
    let mut args = Vec::new();
    while let Some(arg) = raw_args.next() {
        if arg == updates::ARG_OPEN_UPDATES {
            open_updates = true;
        } else if arg == updates::ARG_CONNECT_PROFILE {
            connect_profile = raw_args.next();
        } else {
            args.push(arg);
        }
    }
    if let Some(profile_id) = connect_profile {
        if let Err(error) = run_profile(&profile_id) {
            tracing::error!("{error:#}");
            dialog::show_error(
                None,
                &format!("{} cannot continue.", win::APP_NAME),
                &dialog::explain(&error),
            );
        }
        return;
    }
    let cli = match Cli::parse(args) {
        Ok(cli) if !cli.help => cli,
        Ok(_) => return usage(Icon::Information, "Command line"),
        Err(error) => return usage(Icon::Error, &error),
    };
    if let Err(error) = run(&cli, open_updates) {
        tracing::error!("{error:#}");
        dialog::show_error(
            None,
            &format!("{} cannot continue.", win::APP_NAME),
            &dialog::explain(&error),
        );
    }
}

fn run(cli: &Cli, open_updates: bool) -> anyhow::Result<()> {
    let leader = updates::register(cli.connects())?;
    let file = cli.file.as_deref().map(Path::new);
    if cli.connects() {
        let mut settings = match file {
            Some(path) => open(path)?,
            None => Settings::default(),
        };
        cli.apply(&mut settings);
        // Approval covers the effective settings, including command-line overrides.
        if let Some(path) = file
            && path != launcher::default_file()
            && !confirm(&settings)?
        {
            return Ok(());
        }
        return session::run(session::Options {
            settings,
            public: cli.public,
            profile_id: None,
            wol_mac: None,
        });
    }
    let mut settings = match file {
        Some(path) => open(path)?,
        None => [launcher::default_file(), mstsc_default_file()]
            .iter()
            .find_map(|path| open(path).ok())
            .unwrap_or_default(),
    };
    cli.apply(&mut settings);
    launcher::run(settings, file.map(Path::to_owned), leader, open_updates);
    Ok(())
}

fn run_profile(profile_id: &str) -> anyhow::Result<()> {
    let _leader = updates::register(true)?;
    let store = profiles::ProfileStore::open_default();
    let profile = store.find(profile_id);
    let settings = store.load_settings(profile_id)?;
    store.touch(profile_id);
    let wol_mac = profile
        .map(|p| p.mac_address)
        .filter(|m| !m.trim().is_empty());
    session::run(session::Options {
        settings,
        public: false,
        profile_id: Some(profile_id.to_owned()),
        wol_mac,
    })
}

/// Where `mstsc` keeps its last settings, which are a good start before there are any here.
fn mstsc_default_file() -> PathBuf {
    // SAFETY: Windows allocates the path, which is freed after it was copied.
    let documents = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Documents, KF_FLAG_DEFAULT, None).map(|path| {
            let text = path.to_string().unwrap_or_default();
            CoTaskMemFree(Some(path.0.cast()));
            text
        })
    };
    PathBuf::from(documents.unwrap_or_default()).join("Default.rdp")
}

/// Shows what a connection file does before it does it: files also arrive by mail.
fn confirm(settings: &Settings) -> anyhow::Result<bool> {
    let content = fingerprint(&settings.file.to_bytes());
    let mut approved = TrustStore::load(win::data_directory().join("approved_files"))?;
    if approved.check(&content, &content) == Verdict::Accepted {
        return Ok(true);
    }
    let target = settings.target().context("The file names no computer")?;
    let mut text = match (settings.gateway(), settings.gateway_address()) {
        (Gateway::Never, _) | (_, None) => String::new(),
        (_, Some(gateway)) => format!("Gateway: {gateway}\n"),
    };
    let shared = settings.redirections();
    if shared.is_empty() {
        text.push_str("Nothing on this computer is shared with it.");
    } else {
        text.push_str(&format!("Shared with it: {}", shared.join(", ")));
    }
    let answer = dialog::prompt(
        None,
        Prompt {
            icon: Icon::Shield,
            heading: format!("Connect to {target}?"),
            text,
            code: None,
            table: &[],
            user: None,
            buttons: &["Cancel", "Connect"],
            default: 1,
            checkbox: Some("Don't ask again unless this file changes"),
        },
    );
    if answer.button != Some(1) {
        return Ok(false);
    }
    if answer.checked {
        approved.accept(&content, &content)?;
    }
    Ok(true)
}

fn open(path: &Path) -> anyhow::Result<Settings> {
    let bytes =
        std::fs::read(path).with_context(|| format!("{} cannot be read", path.display()))?;
    let file = RdpFile::parse(&bytes)
        .map_err(|_| anyhow::anyhow!("{} is not a connection file", path.display()))?;
    Ok(Settings { file })
}

/// Shows how to call the program.
fn usage(icon: Icon, heading: &str) {
    let prompt = Prompt {
        code: Some(("Usage", USAGE.into())),
        table: SWITCHES,
        ..Prompt::message(icon, heading, "")
    };
    dialog::prompt(None, prompt);
}

/// Logs warnings to a file that starts over when it gets large. `RDP_RUST_LOG` can ask for more, such
/// as `debug`, which may include names of computers and files.
fn start_log() {
    let configured = std::env::var("RDP_RUST_LOG")
        .ok()
        .and_then(|level| level.parse::<tracing::Level>().ok());
    // Keep connection names, protocol messages and input contents out of normal performance reports.
    let filter = tracing_subscriber::filter::Targets::new()
        .with_default(configured.unwrap_or(tracing::Level::WARN))
        .with_target(
            "rdp_performance",
            configured.unwrap_or(tracing::Level::INFO),
        );
    let path = win::local_directory().join(win::LOG_FILE_NAME);
    if std::fs::metadata(&path).is_ok_and(|file| file.len() > 1 << 20) {
        let _ = std::fs::remove_file(&path);
    }
    // Appending lets several sessions write to it.
    if let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use tracing_subscriber::prelude::*;
        tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .with_writer(std::sync::Mutex::new(file))
                    .with_filter(filter),
            )
            .init();
    }
    // There is no console that could show a panic.
    std::panic::set_hook(Box::new(|panic| tracing::error!("{panic}")));
}
