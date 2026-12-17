# Architecture & Module Map

## Workspace Topology

- **Workspace members** (`Cargo.toml`): `crates/core`, `crates/app`.
- **Excluded crates** (run with `--manifest-path`):
  - `tools/fxc` — local HLSL shader compiler wrapper used by GPUI (`mise run setup` builds it).
  - `tools/test-server` — local loopback RDP + RD Gateway test server.
  - `vendor/ironrdp-client` — patched IronRDP client (input scheduling, concurrent I/O, gateway auth). See `vendor/README.md`.
  - `vendor/ironrdp-mstsgu` — RD Gateway transport with its own test suite (`--features rustls --target-dir target/mstsgu`).
  - `benches/decode-path` — local decode/render benchmark.

## Process & Startup Model (`crates/app/src/main.rs`)

1. `main()` initializes logging (`%LOCALAPPDATA%\rdp-rust[-dev]\rdp-rust[-dev].log`), OLE (for clipboard), and checks `updates::run_helper()`.
2. Parses `mstsc`-compatible CLI flags via `rdp_rust_core::cli::Cli`.
3. **Connecting mode** (`cli.connects()`): loads the `.rdp` file (if any), applies CLI overrides, prompts for redirection approval if the file is external (i.e. `!= launcher::default_file()`), and enters `session::run(...)`.
4. **Launcher mode** (`!cli.connects()`): loads an explicit file (for `/edit`) or falls back to `Default.rdp` / `Documents\Default.rdp`, applies CLI overrides, and enters `launcher::run(...)`.
5. Launching a connection from the launcher writes `Default.rdp`, spawns `current_exe()` with `RDP_RUST_PROFILE_ID` (when launched from a saved profile), and closes the launcher window.

## Module Responsibilities

### `crates/core/src/` (pure Rust, unit-tested without Win32 UI)
- `address.rs` — `host[:port]` parsing/formatting (IPv4, IPv6 brackets, hostnames).
- `cli.rs` — `mstsc` switches (`/v`, `/g`, `/f`, `/w`, `/h`, `/multimon`, `/span`, `/admin`, `/restrictedAdmin`, `/remoteGuard`, `/vmconnect`, `/public`, `/prompt`, `/edit`, `/?`).
- `rdp_file.rs` — lossless `.rdp` parser/serializer (UTF-16 LE / UTF-8, preserves untouched lines).
- `settings.rs` — typed defaults and accessors over `RdpFile` (target, gateway, display, redirections, transport, security).
- `trust.rs` — SHA-256 TOFU pin store (`known_hosts`, `approved_files`) with `list`, `remove`, `clear`.

### `crates/app/src/` (Windows UI, D3D11/D2D, IronRDP integration)
- `launcher.rs` — GPUI unified shell: persistent sidebar + Home Screen (Saved Computers grid/list, search, Quick Connect), Computer Editor (all `.rdp` tabs), Settings & Security, Updates.
- `profiles.rs` — saved computer profiles (`index.json`, `<id>.rdp`, `<id>.bmp` thumbnails, badges, duplicate, relative timestamps).
- `drives.rs` — Win32 logical drive enumeration + `drivestoredirect` parsing (`*`, `DynamicDrives`, letters).
- `theme.rs` — accent theme presets (`auto`, `blue`, `orange`, `emerald`, `violet`, `neutral`) + custom hex overrides in `theme.json`.
- `motion.rs` — cubic ease-out GPUI transitions (`reveal`, `reveal_staggered`, `slide_in_x`), honoring `SPI_GETCLIENTAREAANIMATION`.
- `dialog.rs` — self-contained GPUI modal prompts (credentials, certificate trust, errors) on dedicated threads.
- `session.rs` — Win32 message loop, D3D11 presenter, full-screen/multi-monitor management, IME, pointer/keyboard hooks, thumbnail capture on disconnect.
- `engine.rs` — background Tokio runtime bridging IronRDP events, UDP/TCP/Gateway, EGFX/H.264, RDPEI, DisplayControl, Camera, Remote Guard, VMConnect.
- `render.rs`, `streams.rs`, `view.rs`, `cursor.rs`, `screenshot.rs` — D3D11 surface upload, frame coalescing, scaling math, cursor bitmaps, DIB/BMP clipboard & thumbnail encoding.
- `bar.rs`, `paint.rs`, `panel.rs`, `place.rs`, `titlebar.rs`, `network.rs` — Direct2D full-screen connection bar (with hover tooltips), overlay status panel, edge snapping, network stats.
- `monitors.rs`, `pointer.rs`, `input.rs` — Win32 monitor/DPI enumeration, `WM_POINTER*` touch/pen translation, scancode/keyboard state.
- `credentials.rs` — Windows Credential Manager storage (`rdp-rust/*` or `rdp-rust-dev/*`) + volatile memory wipe on `Drop`.
- `win.rs` — build identity constants (`IS_DEV`, `APP_NAME`, `DATA_DIR_NAME`, `CREDENTIAL_PREFIX`, `LOG_FILE_NAME`) and Win32 helpers.
- `updates/` — Ed25519-verified GitHub Release update checker and installer handoff (disabled when `IS_DEV`).

## Runtime Data Directories

| Purpose | Production | Dev (`--features dev`) |
| --- | --- | --- |
| Roaming data (profiles, `Default.rdp`, `recent`, `theme.json`, trust stores) | `%APPDATA%\rdp-rust\` | `%APPDATA%\rdp-rust-dev\` |
| Logs & staged updates | `%LOCALAPPDATA%\rdp-rust\` | `%LOCALAPPDATA%\rdp-rust-dev\` |
| Install executable | `%LOCALAPPDATA%\Programs\RDP Rust\rdp-rust.exe` | `%LOCALAPPDATA%\Programs\RDP Rust Dev\rdp-rust-dev.exe` |
| Credential Manager prefix | `rdp-rust/` | `rdp-rust-dev/` |
| Saved screenshots | `%USERPROFILE%\Pictures\RDP Rust\` | `%USERPROFILE%\Pictures\RDP Rust Dev\` |
