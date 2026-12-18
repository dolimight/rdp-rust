# AGENTS.md

**RDP Rust** is a Windows Remote Desktop (`mstsc`-compatible) client built in Rust: a GPUI launcher (`crates/app`), a pure-Rust settings/CLI/trust core (`crates/core`), IronRDP transport patches (`vendor/`), Inno Setup installers (`installer/`), and an Astro landing site (`site/`).

> This file is intentionally brief. Load only the topic guide you need from `docs/agents/`.

## Non-Negotiable Toolchain Rules

1. **Always run Cargo and Python through `mise`** (`mise run …` or `mise exec -- …`). `mise.toml` selects `stable-x86_64-pc-windows-gnullvm`, LLVM MinGW, and `GPUI_FXC_PATH`. Running bare `cargo` fails looking for MSVC `link.exe`.
2. **Every session runs in its own OS process.** The launcher writes `Default.rdp` and spawns `current_exe()` with it.
3. **Never touch production identity in Dev work:** keep the production Inno Setup `AppId` (`{3C0E6C0B-6C0F-4D0B-9B6E-52B7A6C1D94E}`) unchanged so upgrades find existing installs.
4. **Never commit secrets, personal `.rdp` files, logs, or credentials.** Always zeroize password buffers on drop (see `crates/app/src/credentials.rs` and `dialog.rs`).
5. **After dependency changes** (`Cargo.toml` / `Cargo.lock`), regenerate and verify notices:
   ```powershell
   mise exec -- python scripts/notices.py
   mise exec -- python scripts/notices.py --check
   ```
6. **Never use em dashes (U+2014) anywhere** in UI copy, code comments, website text, or docs. Use colons, commas, periods, or plain hyphens (`-`) instead.
7. **Never merge or push directly to `main` without explicit approval:** always commit on a feature branch, open a pull request, and build/install locally in Dev mode (`mise run installer-dev`) for testing first. Only merge or trigger releases (`gh workflow run release.yml --ref main -f channel=nightly`, or `channel=stable` / `vX.Y.Z` tag) when the user explicitly approves.

## Essential Commands

```powershell
# Format & test (fast feedback loop)
mise exec -- cargo fmt --all -- --check
mise run test

# Gateway crate (outside workspace)
mise exec -- cargo test --locked --manifest-path vendor/ironrdp-mstsgu/Cargo.toml --features rustls --target-dir target/mstsgu

# Release script tests
node --test scripts/release.test.mjs

# Local side-by-side Dev app (does not touch production install/settings/credentials)
mise run dev              # debug run as "RDP Rust Dev"
mise run build-dev        # optimized target\dev\rdp-rust-dev.exe
mise run installer-dev    # target\installer\rdp-rust-<version>-dev-setup.exe

# Production build & installer
mise run build
mise run installer

# Website (Astro + pnpm 12)
Set-Location site; pnpm build
```

## Progressive Disclosure: Read Only What Matches Your Task

| Topic | Read |
| --- | --- |
| Product context, users, positioning, brand & accessibility commitments | [PRODUCT.md](PRODUCT.md) |
| Visual design system, tokens, named rules, component specs (Impeccable) | [DESIGN.md](DESIGN.md) |
| Repo layout, crates, module map, data directories | [docs/agents/architecture.md](docs/agents/architecture.md) |
| GPUI Home Screen, pure-black theme, custom `theme.json`, icons, animations, D2D toolbar/dialogs | [docs/agents/ui-and-theming.md](docs/agents/ui-and-theming.md) |
| Win32 session loop, IronRDP engine, credentials/gateway/NLA, multi-monitor, touch/pen/IME, loopback test server | [docs/agents/session-and-protocol.md](docs/agents/session-and-protocol.md) |
| Side-by-side Dev channel, icons, Inno Setup, `scripts/release.mjs`, Ed25519 updates, Authenticode, WinGet, GitHub Actions | [docs/agents/dev-and-release.md](docs/agents/dev-and-release.md) |
| Marketing website (`site/`), Cloudflare Workers deploy, live release download CTA | [docs/agents/site.md](docs/agents/site.md) |
