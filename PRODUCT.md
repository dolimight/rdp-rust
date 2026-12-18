# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Windows power users, developers, IT administrators, and homelabbers who connect to remote Windows desktops and servers daily and want a fast, modern, open-source replacement for `mstsc.exe`. They manage mixes of work machines, corporate RD Gateways, local homelab hosts, and Hyper-V VMs, often switching between multiple sessions across multi-monitor setups.

## Product Purpose

RDP Rust is a native Windows x64 Remote Desktop client built in Rust (GPUI launcher + Win32/Direct3D 11/Direct2D session windows + IronRDP transport), paired with its official Astro landing and download website (`site/`, deployed to `rdp-rust.wjochman.dev`). Success means opening a saved computer with a double-click, connecting reliably with one sign-in prompt and clear trust verification, and working in full screen with native-grade input, display scaling, and toolbar controls.

## Positioning

A transparent, standalone, open-source Rust alternative to Windows Remote Desktop (`mstsc.exe`) that preserves `.rdp` file and CLI switch compatibility while adding a modern Saved Computers library, process-isolated sessions, Ed25519-verified in-app updates, and zero-telemetry local storage.

## Operating Context

- **Windows desktop client (`crates/app`, `crates/core`):** Per-user install at `%LOCALAPPDATA%\Programs\RDP Rust\rdp-rust.exe` (with an isolated side-by-side `RDP Rust Dev` channel for local testing). Every remote session spawns in its own OS process.
- **Connection workflows:** Double-clicking a saved computer profile on the Home Screen, running Quick Connect, opening or `/edit`-ing `.rdp` files, or invoking `mstsc`-compatible PowerShell CLI switches (`/v`, `/g`, `/f`, `/multimon`, `/span`, `/remoteGuard`, `/vmconnect`, `/public`, `/prompt`).
- **Local storage & trust:** Passwords live in Windows Credential Manager (`rdp-rust/*` or `rdp-rust-dev/*`); profiles, thumbnails, `Default.rdp`, `theme.json`, and SHA-256 TOFU pin stores (`known_hosts`, `approved_files`) live in `%APPDATA%\rdp-rust[-dev]`.
- **Web distribution (`site/`):** Static Astro + React site on Cloudflare Workers resolving the latest GitHub Releases Windows installer directly from `github.com/dolimight/rdp-rust/releases/download/`.

## Capabilities and Constraints

- **Protocol & session features:** Direct TCP/UDP RDP and RD Gateway (`ironrdp-mstsgu`), NLA/CredSSP with `INFO_AUTOLOGON` and shared gateway credentials (`promptcredentialonce=1`), EGFX/H.264, multi-monitor full screen (`/multimon`, `/span`, MS-RDPEDISP), touch/pen (MS-RDPEI) and IME (MS-RDPETXT), drive/clipboard/audio/camera/smartcard/WebAuthn redirection, Remote Credential Guard, Hyper-V VMConnect, and framebuffer screenshots (`CF_DIB` + `.bmp` + last-session profile thumbnails).
- **Launcher UX:** Persistent sidebar across Home (Saved Computers grid/list, groups, search, Quick Connect), Computer Editor (all `.rdp` tabs), Settings & Security (theme selector, saved logins, pinned certificates, approved `.rdp` files), and Updates. Launcher closes automatically upon starting a session.
- **Security & packaging constraints:** Keep production Inno Setup `AppId` (`{3C0E6C0B-6C0F-4D0B-9B6E-52B7A6C1D94E}`) intact; wipe credential buffers on drop; keep `PRIVACY.md` accurate (no telemetry); update `THIRD_PARTY_NOTICES.md` whenever Rust dependencies change; Windows Authenticode signing is optional/pending certificate setup.
- **Undecided:** Custom user-authored theme editor UI (currently file-backed via `theme.json` overrides alongside built-in presets).

## Brand Commitments

- **Name:** `RDP Rust` (production) and `RDP Rust Dev` (side-by-side local development channel).
- **Affiliation notice:** Independent open-source software (Apache 2.0), unaffiliated with Microsoft, the Rust Foundation, or the Rust Project.
- **Binding visual constraints volunteered by the user:** Pure-black neutral dark theme (`#09090B` / `#000000` family, no blue-slate cast) across the desktop app; sky-blue accent in the Dev channel and customizable accent theme support (`theme.json` + presets); distinct blue dev icon alongside the release icon.
- **Copy constraint:** Never use em dashes (U+2014) anywhere in app UI, website copy, or project documentation. Use colons, commas, periods, or plain hyphens (`-`) instead.

## Evidence on Hand

- Application source and icons: `assets/rdp-rust.svg`, `assets/rdp-rust.png`, `assets/rdp-rust-dev.svg`, `assets/rdp-rust-dev.png`, `docs/launcher.png`.
- Marketing site: `site/src/` (Astro components, interactive `HeroWalkthrough.tsx`, live GitHub Releases download resolver in `site/src/lib/release.ts`).
- Policies & notices: `README.md`, `PRIVACY.md`, `SECURITY.md`, `CONTRIBUTING.md`, `THIRD_PARTY_NOTICES.md`.
- **Absences (do not fabricate):** No customer testimonials, enterprise logos, paid pricing tiers, or third-party benchmark awards.

## Product Principles

1. **Instant connection, zero ceremony:** Saved computers open on double-click and the launcher steps out of the way the moment a session starts.
2. **Drop-in Windows familiarity, modern ergonomics:** Honor `.rdp` files, `mstsc` switches, Windows Credential Manager, and native windowing while removing legacy clutter.
3. **Explicit trust and local ownership:** Every certificate pin, redirected resource, saved credential, and signed update is visible, revocable, and kept on the user's machine.
4. **Isolation by default:** Separate OS processes per session and a fully isolated Dev channel protect active work from crashes or experiments.
5. **Restrained craft:** Precision, speed, and scannability outrank decorative chrome in both the desktop client and its session overlay.

## Accessibility & Inclusion

- Respect Windows `SPI_GETCLIENTAREAANIMATION` so all GPUI reveal and stagger animations disable automatically when system animations are turned off.
- Full keyboard navigation on Home (arrow keys, `Enter`, `Ctrl+F`, `Ctrl+N`, `Escape`), full-screen session shortcuts (`Ctrl+Alt+Break`, `Ctrl+Alt+End`), and per-monitor DPI scaling.
