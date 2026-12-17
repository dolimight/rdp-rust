# Contributing to RDP Rust

## Windows setup

Install PowerShell 7, Python 3.10+ and Node.js 22+. Use a short checkout path such as `C:\src\rdp-rust`. Install [rustup](https://rustup.rs/) and [mise](https://mise.jdx.dev/), review [mise.toml](mise.toml), then run these commands from the repository root in PowerShell.

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnullvm --component rustfmt --component rust-docs
mise trust
mise install
mise run build
.\target\release\rdp-rust.exe
```

The build uses LLVM MinGW, CMake and the local [shader compiler](tools/fxc). Run Cargo through mise so it picks up the correct linker and shader compiler.

### Create the installer

Install [Inno Setup 6](https://jrsoftware.org/isinfo.php) for the current user at its default location, then run `mise run installer`. The versioned setup executable appears in `target\installer`. Keep the existing AppId in [rdp-rust.iss](installer/rdp-rust.iss) so upgrades find the installed application.

### Side-by-side local dev build

To install and test local changes alongside a production install without touching production settings, credentials, logs or auto-updates:

```powershell
mise run dev             # Run debug build directly as "RDP Rust Dev"
mise run build-dev       # Build optimized target\dev\rdp-rust-dev.exe
mise run installer-dev   # Build target\installer\rdp-rust-<version>-dev-setup.exe
```

Dev builds use a separate Inno Setup `AppId`, install to `%LOCALAPPDATA%\Programs\RDP Rust Dev\rdp-rust-dev.exe`, store data in `%APPDATA%\rdp-rust-dev` and `%LOCALAPPDATA%\rdp-rust-dev`, use the `rdp-rust-dev/*` Windows Credential Manager namespace, show a **DEV** badge in the title bar, and disable in-app GitHub auto-updates.

## Checks

```powershell
mise exec -- cargo fmt --all -- --check
mise run test
mise exec -- cargo test --manifest-path vendor/ironrdp-mstsgu/Cargo.toml --features rustls --target-dir target/mstsgu
```

The gateway crate has a separate test suite outside the workspace. For changes to input, display or gateway behavior, exercise a local session as well.

### Local session

Start the [loopback server](tools/test-server) in one terminal.

```powershell
mise exec -- cargo run --manifest-path tools/test-server/Cargo.toml -- --port 3390 --bound-gateway 4430
```

In another terminal, run either command against the local test server.

```powershell
.\target\release\rdp-rust.exe /v:127.0.0.1:3390 /prompt
.\target\release\rdp-rust.exe /v:office.test:3390 /g:127.0.0.1:4430 /prompt
```

Use the fixture login `user` and password `pass`. The test server logs input and generates a local self-signed certificate. Use only fictional data. Check pointer alignment, key presses, resizing, full-screen transitions and the toolbar before closing the connection.

## Source map

| Path | Responsibility |
| --- | --- |
| [crates/app](crates/app/src) | GPUI launcher, Windows session windows, input, rendering and transport integration |
| [crates/core](crates/core/src) | Command line, addresses, connection files, settings and trust decisions |
| [vendor](vendor) | IronRDP patches for input scheduling, gateway authentication and concurrent reads and writes |
| [benches/decode-path](benches/decode-path) | Local graphics benchmarking |
| [installer](installer) | Per-user Windows setup and file associations |

Consult the [RDP specification](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-rdpbcgr/) and [local changes](vendor/README.md). Check the implementation before claiming support for a setting.

The source artwork is [rdp-rust.svg](assets/rdp-rust.svg). With Python and `resvg_py==0.5.0` installed, run `python assets/icon.py` to rebuild the Windows icons and installer panel.

## Submitting changes

Keep each change focused. Describe the user-visible behavior, the checks you ran and any untested configurations. For UI changes, capture the affected state using fictional data. Keep plans, personal connection files, logs and credentials out of commits

## Release checks

Run `node --test scripts/release.test.mjs` in addition to the Rust checks. The [release workflow](.github/workflows/release.yml) checks main twice per hour. Scheduled Nightlies require new commits and at least six hours since the previous Nightly. A manual Nightly skips those gates. The Stable action rebuilds the exact latest Nightly commit with its plain version. A plain `vX.Y.Z` tag builds a hotfix from that commit.

Use a disposable checkout for version stamping. The workflow signs the channel manifest with the private Ed25519 key in the release environment secret `RDP_UPDATE_KEY`. The client pins the matching public key, checks the channel, Windows target, version, installer length and SHA-256, and rechecks the package before installation. This signature covers the update manifest. Windows Authenticode signing is separate. Keep private keys out of the checkout and logs.

For manual validation, use an isolated Windows profile. Confirm that another open launcher blocks restart, Later preserves the package, and the new version is confirmed after restart. Never test with a live remote session

After dependency changes, regenerate notices with `mise exec -- python scripts/notices.py`, review upstream terms and run `mise exec -- python scripts/notices.py --check`. Pin workflow actions to reviewed commit hashes
