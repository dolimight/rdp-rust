# Privacy and local data

RDP Rust connects to the desktop and gateway you select. Their operators can see your connection and authentication activity. Only enable clipboard, drive and other resource redirection for computers you trust. A remote computer can access redirected data during a session.

## On this computer

- Windows Credential Manager stores saved secrets under `rdp-rust/computer/` and `rdp-rust/gateway/`. The client can also read matching legacy and `TERMSRV/` entries. Use Credential Manager to remove saved credentials
- `%APPDATA%\rdp-rust` holds connection defaults, recent computers, certificate trust decisions, file approvals and preferences. The client can read `Default.rdp` in Documents as a fallback. Connection files can retain unfamiliar settings, hostnames and account names
- `%LOCALAPPDATA%\rdp-rust` holds downloaded updates and diagnostic logs. Logs may contain addresses, errors and periodic session metrics. Review and redact excerpts before sharing
- Public computer mode limits credential and bitmap persistence. It does not erase history, settings or logs

Close all sessions before removing local data. Removing settings also resets trust decisions. Remove saved connection files and credentials separately if appropriate.

## Network requests

The launcher and its optional background tray monitor check GitHub for signed updates every 15 minutes using conditional ETag requests (and 15 to 30 seconds after startup) when enabled, and you can disable background checks in **Updates** or check manually. GitHub receives normal request metadata including your IP address and client identification. For private releases, the GitHub CLI can use your signed-in account. Downloads use GitHub release storage. See [GitHub's privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).

RDP Rust does not send diagnostic logs or session metrics to the developer
