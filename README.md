<p align="center">
  <img src="assets/rdp-rust.png" width="80" alt="">
</p>
<h1 align="center">RDP Rust</h1>
<p align="center">A native Remote Desktop client for Windows, built with Rust and IronRDP</p>
<p align="center">
  <a href="#get-started">Get started</a> ·
  <a href="#command-line">Command line</a> ·
  <a href="CONTRIBUTING.md">Development</a>
</p>

<p align="center">
  <img src="docs/launcher.png" width="616" alt="RDP Rust launcher showing the computer address, connection settings and recent desktops">
</p>

## Get started

RDP Rust runs on Windows x64. Connect directly to a remote computer or use an RD Gateway. Each connection opens in its own process, so you can work with several desktops at once.

**From an installer** — Run the Windows setup executable, then open **RDP Rust** from Start. Setup installs for your Windows account and adds RDP Rust to **Open with** for `.rdp` files.

**From source** — Follow the [Windows build instructions](CONTRIBUTING.md#windows-setup) to run the client or create the installer. Windows installers are available from [GitHub Releases](https://github.com/dolimight/rdp-rust/releases).

1. Enter a computer name or `host:port`, or choose **Open** to edit an existing `.rdp` file
2. If your organization uses a gateway, enter its address on the **Gateway** tab
3. Choose **Connect** to start the session, or **Save as…** to reuse the configuration

## In-app updates

Install an updater-enabled build (0.1.1 or newer) once at the default per-user location. Builds from 0.1.2 onward can read public releases without signing in. For private releases or older builds, install [GitHub CLI](https://cli.github.com/) and run `gh auth login` with an account that can read the repository. Restart the launcher after installing the CLI.

Open **Updates** in the launcher. Choose **Stable** for regular releases or enable **Nightly** for previews. Click **Check now** to see release notes. Select **Download** or enable automatic downloads. Choose **Later** to keep the verified installer for another launch.

**Restart and update** requires saved settings and all other RDP Rust windows and sessions to be closed. The app confirms the version after it restarts. Switching back to Stable waits for a newer version. The launcher checks after 15 seconds and every four minutes while open. Connection processes never poll for updates.

## During a session

| Action | How |
| --- | --- |
| Toggle full screen | Press **Ctrl + Alt + Break** |
| Send Ctrl + Alt + Delete to the remote desktop | Press **Ctrl + Alt + End** |
| Move the full-screen toolbar | Drag its logo to any screen edge |
| Keep controls within reach | Click the logo to collapse or expand, then use the pin to keep the toolbar open |
| Inspect the connection | Click the signal bars to show transfer rates and latency |

The latency label identifies the measurement. **RDP** uses a session round trip. **GW** measures the TCP connection to the gateway. **TCP** measures the direct connection. A dash means there is no recent sample.

## Command line

These PowerShell examples use the default per-user installation path.

```powershell
$rdp = "$env:LOCALAPPDATA\Programs\RDP Rust\rdp-rust.exe"

& $rdp /v:studio.example.com /f
& $rdp /v:office.example.com /g:gateway.example.com /prompt
& $rdp /edit ".\Office.rdp"
```

See the [supported switches](crates/core/src/cli.rs) for all options.

## Local data

RDP Rust stores saved passwords in Windows Credential Manager. Default connection settings, recent computers and toolbar preferences live in `%APPDATA%\rdp-rust`. The diagnostic log is at `%LOCALAPPDATA%\rdp-rust\rdp-rust.log`.

When reporting a connection issue, include the app version, Windows version, whether a gateway was involved and the steps that reproduce it. Remove addresses, usernames and other identifying details from any log excerpts.

See [Privacy](PRIVACY.md) for storage and network activity and [Security](SECURITY.md) for private reporting and installer verification. Current installers have no Windows Authenticode signature.

## License and support

RDP Rust is an independent project licensed under [Apache 2.0](LICENSE). It is not affiliated with Microsoft. Dependencies and icons retain their [own licenses](THIRD_PARTY_NOTICES.md). See the [IronRDP changes](vendor/README.md) for details.

<a href="https://www.buymeacoffee.com/dolimight"><img src="docs/buymeacoffee-button.png" alt="Buy me a coffee" width="150"></a>
