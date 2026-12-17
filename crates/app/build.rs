//! Compiles the icon and the version into the executable.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    for input in [
        "rdp-rust.rc",
        "../../assets/rdp-rust.ico",
        "../../assets/rdp-rust-dev.ico",
    ] {
        println!("cargo:rerun-if-changed={input}");
    }
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_DEV");
    let is_dev = std::env::var_os("CARGO_FEATURE_DEV").is_some()
        || std::env::var("PROFILE").as_deref() == Ok("debug");
    let object =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("rdp-rust.res.o");
    let version = env!("CARGO_PKG_VERSION");
    let numeric = version.split_once('-').map_or(version, |v| v.0);
    for field in numeric.split('.') {
        field
            .parse::<u16>()
            .expect("version component must fit in Windows VERSIONINFO");
    }
    let (app_name, internal_name, original_filename, version_text, icon_path) = if is_dev {
        (
            "RDP Rust Dev",
            "rdp-rust-dev",
            "rdp-rust-dev.exe",
            format!("{version}-dev"),
            "../../assets/rdp-rust-dev.ico",
        )
    } else {
        (
            "RDP Rust",
            "rdp-rust",
            "rdp-rust.exe",
            version.to_owned(),
            "../../assets/rdp-rust.ico",
        )
    };
    let status = Command::new("windres")
        .arg(format!("-DVERSION_NUMBERS={},0", numeric.replace('.', ",")))
        .arg(format!("-DVERSION_TEXT=\\\"{version_text}\\\""))
        .arg(format!("-DAPP_NAME=\\\"{app_name}\\\""))
        .arg(format!("-DINTERNAL_NAME=\\\"{internal_name}\\\""))
        .arg(format!("-DORIGINAL_FILENAME=\\\"{original_filename}\\\""))
        .arg(format!("-DICON_PATH=\\\"{icon_path}\\\""))
        .arg("rdp-rust.rc")
        .arg(&object)
        .status();
    assert!(
        status
            .expect("windres must be on PATH; build through mise")
            .success(),
        "windres failed"
    );
    println!("cargo:rustc-link-arg-bins={}", object.display());
}
