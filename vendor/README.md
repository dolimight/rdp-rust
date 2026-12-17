# IronRDP modifications

These are modified copies of [IronRDP](https://github.com/Devolutions/IronRDP). Both crates retain the upstream MIT and Apache 2.0 license files. RDP Rust uses the MIT option for these copies.

- **ironrdp-client 0.2.0** changes input scheduling, connection timeouts and transport accounting for the session toolbar
- **ironrdp-mstsgu 0.1.1** changes gateway authentication and TLS channel binding, separates reads and writes with bounded queues, splits large writes and uses native name resolution on Windows

Review the changes when updating either crate. Run the gateway tests separately as described in CONTRIBUTING.md
