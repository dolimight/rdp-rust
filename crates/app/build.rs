//! Compiles the icon and the version into the executable.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    for input in ["rdp-rust.rc", "../../assets/rdp-rust.ico"] {
        println!("cargo:rerun-if-changed={input}");
    }
    let object =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR")).join("rdp-rust.res.o");
    let version = env!("CARGO_PKG_VERSION");
    let numeric = version.split_once('-').map_or(version, |v| v.0);
    for field in numeric.split('.') {
        field
            .parse::<u16>()
            .expect("version component must fit in Windows VERSIONINFO");
    }
    let status = Command::new("windres")
        .arg(format!("-DVERSION_NUMBERS={},0", numeric.replace('.', ",")))
        .arg(format!("-DVERSION_TEXT=\\\"{version}\\\""))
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
