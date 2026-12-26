# Luma LAN

Windows x64 desktop client written in Rust. Keep builds and comparisons on GitHub Actions unless the user requests local work. In PowerShell invoke programs directly.

- Network transport, relay endpoints, peer lifecycle and watchdog are in src/network.rs.
- Standby ranking, incident reporting and route health live in src/guard.rs. Packet duplication and reordering live in src/resilience.rs.
- Preserve the existing wire format and the Russian UI. Keep public documentation in English.
- Use the Windows preview workflow for package checks. The outages workflow compares the current commit with a baseline tag. Its virtual clock covers routing decisions only. Run live transport checks separately.
- A preview is not a public release. Publishing a stable tag also impacts auto-update clients.
