# Session, Protocol & Local Testing

## Threading & State Model (`crates/app/src/session.rs`, `engine.rs`)

- `session.rs` runs entirely on the Win32 UI thread. Because Win32 re-enters `WndProc` during modals/resizes, mutable session state lives in `Cell` / `RefCell` borrowed only for single steps and never held across Win32 calls.
- `engine.rs` owns a background Tokio runtime running IronRDP (`ironrdp-client`) and notifies the Win32 window via `PostMessageW(..., WM_WAKE, ...)` while coalescing dirty framebuffer rects through `streams.rs` (`Frames`).

## Credentials, Autologon & Gateway (`credentials.rs`, `session.rs`, `engine.rs`)

- **Volatile memory wipe:** `Login` (`credentials.rs`) and `Answer` (`dialog.rs`) zeroize passwords via `Drop` using `write_volatile` + `compiler_fence`. Because they implement `Drop`, do not move fields out with `..Default::default()` struct update syntax (avoid `E0509`); construct fields explicitly or `std::mem::take`.
- **Preventing double password prompts:**
  - `engine.rs` enables `.with_autologon(true)` (`INFO_AUTOLOGON`) so Windows does not re-prompt at the remote desktop logon screen after NLA/CredSSP succeeds.
  - `promptcredentialonce` defaults to `1` in `crates/core/src/settings.rs` so gateway + computer share one prompt by default.
  - If a shared login passes the RD Gateway and only the target computer refuses it, `session.rs` preserves the working gateway login and re-prompts only for the computer login.

## Supported Protocol Features (`crates/app/Cargo.toml`, `engine.rs`, `settings.rs`)

- **Transport & graphics:** UDP transport (`use udp transport`), EGFX (`use graphics pipeline`), hardware H.264 (`use h264`), RD Gateway (`vendor/ironrdp-mstsgu`).
- **Multi-monitor (`monitors.rs`):** Enumerates monitors + per-monitor DPI, filters by `selectedmonitors`, sends GCC `ClientMonitorData` on connect, and sends MS-RDPEDISP `DisplayControlMonitorLayout` on resize/monitor changes. Supports `/multimon` and `/span`.
- **Touch, Pen & IME (`pointer.rs`, `session.rs`):** Translates `WM_POINTER*` into MS-RDPEI `TouchEventPdu` / `PenEventPdu`; translates `WM_IME_COMPOSITION` into MS-RDPETXT `CommitText` (with Unicode fallback) and positions the IME window via `ImmSetCompositionWindow`.
- **Redirections & security:** Clipboard, audio playback/capture, drives (`drives.rs`), printers, smart cards, WebAuthn, COM ports, cameras (`redirectcameras`/`camerastoredirect`), Restricted Admin, Remote Credential Guard (`/remoteGuard`), Hyper-V VMConnect (`/vmconnect`, port `2179` default).

## Screenshots & Profile Thumbnails (`screenshot.rs`, `session.rs`, `profiles.rs`)

- Toolbar/menu screenshot copies a 32-bpp bottom-up `CF_DIB` to the Windows clipboard and saves a `.bmp` to `%USERPROFILE%\Pictures\RDP Rust[ Dev]\`.
- On session exit (before `session.engine.take()`), if `!options.public` and `RDP_RUST_PROFILE_ID` is set, `session.rs` snapshots the framebuffer, downscales it to max `320×180` (`screenshot::encode_thumbnail_bmp`), and atomically writes `%APPDATA%\rdp-rust[-dev]\profiles\<id>.bmp`.

## Local Loopback Testing

Always exercise input, display, or gateway changes against the local loopback server before shipping:

```powershell
# Terminal 1: start loopback server (direct port 3390 + RD Gateway port 4430)
mise exec -- cargo run --manifest-path tools/test-server/Cargo.toml -- --port 3390 --bound-gateway 4430

# Terminal 2: test direct or gateway connection (login: user / pass)
.\target\dev\rdp-rust-dev.exe /v:127.0.0.1:3390 /prompt
.\target\dev\rdp-rust-dev.exe /v:office.test:3390 /g:127.0.0.1:4430 /prompt
```

Check pointer alignment, keyboard input, resizing, full-screen transitions, toolbar tooltips, and clean disconnect.
