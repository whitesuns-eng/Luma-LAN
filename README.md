# Pepsa

<img src="docs/Pepsa.png" alt="Pepsa" width="112">

**Play LAN games with friends across the internet.** Pepsa is a Windows app written in Rust. Create a private room, share its name and password, and connect to a friend's virtual IPv4 address from your game.

[Download 2.0.1 for Windows x64](https://github.com/whitesuns-eng/Luma-LAN/releases/download/v2.0.1/Pepsa-2.0.1-windows-x64.zip) · [Release notes and SHA-256](https://github.com/whitesuns-eng/Luma-LAN/releases/tag/v2.0.1) · [Report a problem](https://github.com/whitesuns-eng/Luma-LAN/issues)

**2.0.1 · Windows x64 · Russian interface · English guide**

## New in 2.0.1

Luma LAN is now Pepsa. Exit the old app from the tray before starting Pepsa.exe. Keep your existing profile. The standalone update asset retains its legacy name for compatibility.

- Open **••• → Центр связи** to inspect per-player paths, ping, jitter and probe loss.
- Compare 30-second checks and export a local timeline. With recording and RTSS available, the timeline also shows frame rate changes.
- Earlier relay protection for small UDP packets and shorter duplication after recovery. [Windows comparison with simulated outages](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/53002751461).

## Automatic updates

Install the full Windows ZIP once if you are upgrading from 1.1. Starting with 1.2, Pepsa checks the latest stable GitHub Release at startup and every six hours. The GitHub request includes your app version, not your room or credentials. Disable automatic checks in Settings or use **Проверить и скачать** to check manually.

Updates download in memory over HTTPS. Pepsa checks the GitHub asset URL, version, size, Windows executable format and SHA-256 digest. From 1.5.0 onward the client also checks the signature with its embedded public key. This requires trusting this repository and its maintainers. Only the EXE changes. Releases requiring a new Wintun DLL need a full installation.

Choose **Выход** from the tray to install a pending update. Closing the window only hides it. Start Pepsa again to use the new version. The previous executable is kept as a versioned .bak file beside the app. For recovery, quit Pepsa and restore that backup to the original EXE name. Saved rooms and overlay settings are separate.

## Networking features

* **Connection watchdog** adapts probe frequency to activity and link quality. A stalled lane can be recycled while a responsive alternative carries traffic.
* **Hot standby** checks up to two backup routes with adaptive probes. Regions identify endpoint slots. Two slots can share the same Wi-Fi and upstream link.
* **Burst protection** temporarily strengthens enabled parity and duplication for five seconds after missed acknowledgements or failover. Additional traffic is possible.
* **Route lock** pins the current peer lane for this session. Failover still works. A recovered pinned lane must stay healthy for 300 ms before switching back when a backup is in use.
* **Black Box** keeps up to 15 minutes or 65,536 diagnostic records per network in RAM. Under Settings → Advanced, click **Black Box · скопировать 15 минут** before disconnecting. Paste the result into a text file. Times are UTC Unix milliseconds. No automatic uploads, room names, addresses, passwords, nicknames or packet contents. Records show tunnel probes and traffic counters, not in-game loss.

## Start a session

1. [Download the Windows ZIP](https://github.com/whitesuns-eng/Luma-LAN/releases/download/v2.0.1/Pepsa-2.0.1-windows-x64.zip). Extract the whole folder and keep `wintun.dll` next to `Pepsa.exe`. Approve the Windows administrator prompt to create a virtual adapter.
2. One player selects **+ → Создать сеть** (Create network). Choose a nickname and room name of at least three characters each. Use a long, unique password and share it privately.
3. Friends select **+ → Войти в сеть** (Join network) and enter the same room name and password. Keep the game server running even if the room coordinator changes.
4. Start the game server on its virtual IP. Click the host's address in Pepsa to copy it. Use the game's direct connect option with that IP and the game port.

Closing the window keeps the network running in the system tray. Choose **Выход** to quit. The last room reconnects on launch. The optional overlay starts off every time.

## What's inside

| Feature | What it does |
| --- | --- |
| Mesh connections | Guests can exchange traffic directly when a path is available. Room coordination can move between members. |
| Smart routing | Compares latency, jitter and loss. A cooldown discourages rapid switching between similar paths. |
| Interleaved FEC | Spreads consecutive fragments across five groups. A parity packet can recover one missing fragment per group. |
| Temporary duplication | Sends extra copies over a second path during trouble and discards duplicates at the receiver. This costs bandwidth. |
| Adaptive jitter buffer | Briefly waits for missing sequence numbers when packets arrive out of order. |
| Diagnostics | Inspect route type, traffic, ping, loss and recent events under **Настройки → Дополнительно**. The draggable overlay has adjustable opacity. |

## Before you play

Only join rooms with people you trust. Room members can reach services listening on your virtual interface. Use a trusted coordinator. Public iroh relays may see connection metadata. Saved profiles use Windows DPAPI.

Pepsa carries IPv4 traffic through Wintun. Automatic game discovery varies by game. Allow the game through your firewall if necessary. A long outage can still end a game session. Use the same build on all PCs.

## Build on Windows

Install Rust stable with the MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. Run `cargo test --locked --release` followed by `cargo build --locked --release --features elevated`. Place the official [Wintun](https://www.wintun.net/) x64 DLL alongside the executable in `target/release`.

## Publish a release

Maintainers can run this from any authenticated GitHub CLI session with write access, including a cloud shell. GitHub Actions runs the tests, builds the executable on Windows, checks the Wintun DLL against its SHA-256 digest and publishes the ZIP with a checksum file.

```sh
gh workflow run release.yml --repo whitesuns-eng/Luma-LAN --ref main -f version=2.0.1
```

The version must match Cargo.toml. Use a fresh release number for each publication. Existing release tags are not replaced. [Watch the build](https://github.com/whitesuns-eng/Luma-LAN/actions/workflows/release.yml).

## Stability in 1.2.1

Roster updates run separately from game traffic. A healthy standby can take packets immediately if the selected lane stalls, disappears or builds a backlog. Black Box reports late heartbeat intervals, adapter drops and gaps between delivered data frames. Idle time can also cause a gap.

## What changed in 1.2.2

The following notes describe the earlier 1.2.2 release.

### Standby routes and recovery

Two standby lanes can receive warm-up probes across the existing regional endpoints. Pepsa favors a different transport when scores are close. Direct connections may share a physical link. With duplication enabled, severe packet loss or jitter can trigger two backup copies. The watchdog closes an unresponsive connection earlier when a healthy alternate exists. During a shared outage it staggers retries.

Black Box automatically records incident phases for isolated stalls, shared outages and recovery. Local adapter and queue drops use peer slot zero. These observations cannot identify the physical cause of an outage. Export from Advanced.

### Routing during play

Active and hot standby probes run every 20 ms, or 10 ms during instability. Cold lanes stay at 40 ms. Smart routing weighs jitter and can leave an unstable lane before the hard timeout. Warm reserves favor a mix of direct and relay paths when available. They may share the same internet connection.

Pepsa keeps the route for up to six seconds during a shared interruption. During silence it retains up to four recent unfragmented unicast UDP packets per peer for less than 45 ms. The game controls its own session timeout. Faster checks increase control traffic. No extra mode is required.

### Traffic monitor and idle usage

Idle lanes reduce heartbeat frequency after three quiet seconds. Compatible peers can attach a probe to game traffic, merge loss measurements with standby checks and send shorter checks between full-size probes. Older peers keep the original frame formats.

Advanced shows per-network session totals in MiB. Counters include Pepsa datagrams and successful application stream reads and writes. FEC, fragmentation and duplicate game data count as data. Control includes diagnostic probes, roster traffic and embedded heartbeat bytes. These figures exclude IP, UDP, QUIC and relay framing, transport handshakes and retransmissions.

### Publisher setup

Before a stable release, set the Actions variable LUMA_SIGNING_PUBLIC_KEY to the raw Ed25519 public key (64 lowercase hexadecimal characters). Configure LUMA_SIGNING_KEY as a GitHub Actions secret containing its PEM private key. Never paste the private key in chat or commit it. The manual release workflow only signs on main, verifies the key pair, and publishes the 64-byte .exe.sig alongside the Windows EXE. The signature covers the filename, an LF and the lowercase sha256: digest. This is separate from Windows Authenticode. Preview test keys are discarded.

Inbound lists allow TCP/UDP service ports and matching reply tuples for 120 seconds. With filtering enabled, fragments and other IP protocols are dropped. Tests use synthetic traffic and loopback. Keep the operating system firewall enabled.
