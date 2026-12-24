# Luma LAN

**Play LAN games with friends across the internet.** Luma LAN is a Windows app written in Rust. Create a private room, share its name and password, and connect to a friend's virtual IPv4 address from your game.

[Windows releases](https://github.com/whitesuns-eng/Luma-LAN/releases) · [Report a problem](https://github.com/whitesuns-eng/Luma-LAN/issues)

**1.0.0 · Windows x64 · Russian interface · English guide**

## Start a session

1. Download the Windows ZIP from Releases when available. Extract the whole folder and keep `wintun.dll` next to `LumaLAN.exe`. Approve the Windows administrator prompt to create a virtual adapter.
2. One player selects **+ → Создать сеть** (Create network). Choose a nickname and room name of at least three characters each. Use a long, unique password and share it privately.
3. Friends select **+ → Войти в сеть** (Join network) and enter the same room name and password. Keep the room host online.
4. Start the game server on its virtual IP. Click the host's address in Luma LAN to copy it. Use the game's direct connect option with that IP and the game port.

Closing the window keeps the network running in the system tray. Choose **Выход** to quit. The last room reconnects on launch. The optional overlay starts off every time.

## What's inside

| Feature | What it does |
| --- | --- |
| Mesh connections | Guests can exchange traffic directly when a path is available. The host can forward traffic when needed. |
| Smart routing | Compares latency, jitter and loss. A cooldown discourages rapid switching between similar paths. |
| Interleaved FEC | Spreads consecutive fragments across five groups. A parity packet can recover one missing fragment per group. |
| Temporary duplication | Sends extra copies over a second path during trouble and discards duplicates at the receiver. This costs bandwidth. |
| Adaptive jitter buffer | Briefly waits for missing sequence numbers when packets arrive out of order. |
| Diagnostics | Inspect route type, traffic, ping, loss and recent events under **Настройки → Дополнительно**. The draggable overlay has adjustable opacity. |

## Before you play

Only join rooms with people you trust. Room members can reach services listening on your virtual interface. The host can see forwarded traffic unless the application encrypts it. Public iroh relays may see connection metadata. Saved profiles use Windows DPAPI.

Luma LAN carries IPv4 traffic through Wintun. Automatic game discovery varies by game. Allow the game through your firewall if necessary. A long outage can still end a game session. Use the same build on all PCs.

## Build on Windows

Install Rust stable with the MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. Run `cargo test --locked --release` followed by `cargo build --locked --release --features elevated`. Place the official [Wintun](https://www.wintun.net/) x64 DLL alongside the executable in `target/release`.

## Publish a release

Maintainers can run this from any authenticated GitHub CLI session with write access, including a cloud shell. GitHub Actions runs the tests, builds the executable on Windows, checks the Wintun DLL against its SHA-256 digest and publishes the ZIP with a checksum file.

```sh
gh workflow run release.yml --repo whitesuns-eng/Luma-LAN --ref main -f version=1.0.0
```

The version must match Cargo.toml. Use a fresh release number for each publication. Existing release tags are not replaced. [Watch the build](https://github.com/whitesuns-eng/Luma-LAN/actions/workflows/release.yml).
