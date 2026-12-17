# Reporting a security issue

Please report issues against the latest build. Include the version, Windows build, connection type, expected behavior and a minimal reproduction using fictional endpoints.

Use **Security > Report a vulnerability** on GitHub when available. For a private repository, contact the owner directly or open a private repository issue requesting a secure contact channel. If private reporting is unavailable, request a contact channel without disclosing the issue. Never post exploit details, credentials, connection files or unredacted logs in public.

## Release integrity

The updater checks an Ed25519 signature over the channel manifest, including the installer hash, version and length. Windows Authenticode is separate. Current installers are unsigned by Windows standards. Obtain initial installers only from [project releases](https://github.com/dolimight/rdp-rust/releases). A checksum obtained alongside an installer only detects corruption.

If you suspect a compromised release, stop installing updates and contact the maintainer. Maintainers should pause publication, investigate affected builds and replace compromised keys through an independently verified distribution channel
