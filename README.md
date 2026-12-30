# Luma LAN

**Play LAN games with friends across the internet.** Luma LAN is a Windows app written in Rust. Create a private room, share its name and password, and connect to a friend's virtual IPv4 address from your game.

[Download 1.5.6 for Windows x64](https://github.com/whitesuns-eng/Luma-LAN/releases/download/v1.5.6/LumaLAN-1.5.6-windows-x64.zip) · [Release notes and SHA-256](https://github.com/whitesuns-eng/Luma-LAN/releases/tag/v1.5.6) · [Report a problem](https://github.com/whitesuns-eng/Luma-LAN/issues)

**1.5.6 · Windows x64 · Russian interface · English guide**

## What’s new in 1.5.6

- Adaptive Relay checks four public regions over HTTPS and shares the selected region with connected peers. Update both players to use region hints. Private VPS lists are unchanged.
- The client samples available paths before selecting one. Adaptive timeouts account for latency and jitter. Small datagrams can travel over a backup during a shared stall.
- Local logs include startup stages and retries, with room for eight rotating event files of approximately 8 MiB each.
- [Five-minute stress test](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52670715717) with simulated regional delays. Median fallback ping dropped from 441 to 127 ms while route switches rose from 64 to 73. Real-world latency varies.

**Already using a 1.5.6 preview?** Exit from the tray and install the full ZIP. Automatic updates require a higher version.

## Changes in 1.5.5

Settings now opens in simple mode. Enable **Включить режим разработчика** for routing controls, diagnostics and VPS configuration.

## Changes in 1.5.4

- Select **Aa** beside **+** to switch between Classic and Frutiger Aero. Luma saves the theme in your profile.
- Black Box logs route changes, disconnects, recovery, probe loss, latency spikes, jitter and queue drops in `%LOCALAPPDATA%\LumaLAN\Incidents\events.log`. Local recording is enabled by default and can be disabled in Settings.
- Optional FPS monitoring uses RivaTuner Statistics Server (RTSS) for the foreground application. Changes must reach both 25% and 10 FPS.

## Changes in 1.5.3

- Fixed packet loss caused by independent FEC group counters drifting apart. Update both players. The [90-minute local transport comparison](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52223956816) delivered all 539,972 packets after the fix. It did not reproduce the reported five-second internet outages.
- A dedicated relay path, adaptive probes and staggered restarts help maintain connectivity. The player list shows recovery for up to eight seconds.
- Black Box saves up to 16 local incident snapshots in `%LOCALAPPDATA%\LumaLAN\Incidents` by default. Disable this in Settings.


## Features introduced in 1.5.2

This stable release includes the 1.6 and 1.7 previews. **Preview users should quit from the tray, back up their profile and install the full ZIP manually.** The stable updater skips lower version numbers. Update all participants and private directories together.

- Adaptive routing, short-packet duplication, jitter buffering, packet pacing and batched delivery. Test connection faults in the offline network lab.
- Persistent addresses, saved peer endpoints, multi-room reconnect and a last-seen list. A game server still needs its host.
- Device approval, expiring single-use passes, per-member ports and rights, an admin log and filtering of common Windows service ports.
- Opt-in UDP relay through trusted participants. Intermediaries can read forwarded game packets. Send files up to 128 MiB with explicit recipient consent.
- Signed update checks, resumed downloads, repair and recovery after two failed starts with a verified previous image.

[Linux VPS archive](https://github.com/whitesuns-eng/Luma-LAN/releases/download/v1.5.6/Luma-VPS-1.5.6-linux-x64.tar.gz) · [Mirror setup](vps/MIRROR.md) · [Preview test results and limitations](PREVIEW-1.7.md)

## What’s new in 1.5.1

The updater checks [version.json](https://whitesuns-eng.github.io/Luma-LAN/version.json) first. If that fails, it tries the GitHub Releases API. It displays download progress, HTTP errors and a countdown to the next automatic check. A rate-limited API response schedules a retry using GitHub’s reset time or Retry-After header. Downloads still require a matching SHA-256 digest and Ed25519 signature. If an older client cannot reach the API, quit from the tray and install the full ZIP once.

## What’s new in 1.5.0

Use matching stable builds in every room. Existing room profiles are retained. The hub protocol changed and earlier devices must upgrade together. Regenerate VPS endpoint lists.

Open Advanced → Управление сетью и безопасность. The owner can approve devices, delegate moderation, transfer ownership, isolate ordinary members and limit inbound TCP/UDP ports. Compare full fingerprints over a trusted channel. A kick lasts 60 seconds. A ban follows a saved device identity. Enable approval to prevent entry from newly generated identities. The coordinator is trusted. For persistent enforcement use a pinned directory. Peers cannot merge conflicting policy after a partition.

Favorite rooms sort first. Aliases, event history and settings stay in the Windows DPAPI profile. Copy a room link or scan a QR code and paste the link in the join form. Share the password separately. Changing it in Edit switches to a new room key, so all peers must update the password. Old participants may continue using the old network.

Updates require a detached Ed25519 signature as well as a matching GitHub SHA-256 digest. If you used a 1.5.0 preview, install the full stable ZIP manually to get the release verification key.


Peer hubs are automatic. The old mesh setting is ignored. Upgrade all participants before connecting. Rooms using 1.2.2 are incompatible.

For a private relay, go to Settings → Advanced → Свой ретранслятор / VPS. Choose a room, enter up to four HTTPS Iroh relay origins in the same order on each PC, save and reconnect. Empty fields use the standard servers. An optional pinned directory ID moves membership to a Linux VPS. See the [server guide](vps/README.md).

Members connect directly to each other using four Iroh endpoints each. One participant maintains the directory, and another connected participant can take over. Game packets do not pass through the directory. The room cannot migrate a game server or keep a game running after its host exits. Simultaneous network partitions can lead to competing coordinators. Use trusted peers and a long random password.

- Smart MTU sizes tunnel fragments from the transport datagram limit.
- QoS favors small UDP packets during adapter bursts. Multipath shares bulk frames across healthy routes with similar RTTs.
- IPv4 broadcast and multicast sent through the virtual adapter reach the connected peers. Advanced shows recent UDP announcement ports. Games bound only to the physical NIC may require direct IP.
- A change in the default IPv4 source triggers a route refresh. The virtual adapter stays up.


## Automatic updates

Install the full Windows ZIP once if you are upgrading from 1.1. Starting with 1.2, Luma checks the latest stable GitHub Release at startup and every six hours. The GitHub request includes your app version, not your room or credentials. Disable automatic checks in Settings or use **Проверить и скачать** to check manually.

Updates download in memory over HTTPS. Luma checks the GitHub asset URL, version, size, Windows executable format and SHA-256 digest. From 1.5.0 onward the client also checks the signature with its embedded public key. This requires trusting this repository and its maintainers. Only the EXE changes. Releases requiring a new Wintun DLL need a full installation.

Choose **Выход** from the tray to install a pending update. Closing the window only hides it. Start Luma again to use the new version. The previous executable is kept as a versioned .bak file beside the app. For recovery, quit Luma and restore that backup to the original EXE name. Saved rooms and overlay settings are separate.

## Networking features

* **Connection watchdog** adapts probe frequency to activity and link quality. A stalled lane can be recycled while a responsive alternative carries traffic.
* **Hot standby** checks up to two backup routes with adaptive probes. Regions identify endpoint slots. Two slots can share the same Wi-Fi and upstream link.
* **Burst protection** temporarily strengthens enabled parity and duplication for five seconds after missed acknowledgements or failover. Additional traffic is possible.
* **Route lock** pins the current peer lane for this session. Failover still works. A recovered pinned lane must stay healthy for 300 ms before switching back when a backup is in use.
* **Black Box** keeps up to 15 minutes or 65,536 diagnostic records per network in RAM. Under Settings → Advanced, click **Black Box · скопировать 15 минут** before disconnecting. Paste the result into a text file. Times are UTC Unix milliseconds. No automatic uploads, room names, addresses, passwords, nicknames or packet contents. Records show tunnel probes and traffic counters, not in-game loss.

## Start a session

1. [Download the Windows ZIP](https://github.com/whitesuns-eng/Luma-LAN/releases/download/v1.5.6/LumaLAN-1.5.6-windows-x64.zip). Extract the whole folder and keep `wintun.dll` next to `LumaLAN.exe`. Approve the Windows administrator prompt to create a virtual adapter.
2. One player selects **+ → Создать сеть** (Create network). Choose a nickname and room name of at least three characters each. Use a long, unique password and share it privately.
3. Friends select **+ → Войти в сеть** (Join network) and enter the same room name and password. Keep the game server running even if the room coordinator changes.
4. Start the game server on its virtual IP. Click the host's address in Luma LAN to copy it. Use the game's direct connect option with that IP and the game port.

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

Luma LAN carries IPv4 traffic through Wintun. Automatic game discovery varies by game. Allow the game through your firewall if necessary. A long outage can still end a game session. Use the same build on all PCs.

## Build on Windows

Install Rust stable with the MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK. Run `cargo test --locked --release` followed by `cargo build --locked --release --features elevated`. Place the official [Wintun](https://www.wintun.net/) x64 DLL alongside the executable in `target/release`.

## Publish a release

Maintainers can run this from any authenticated GitHub CLI session with write access, including a cloud shell. GitHub Actions runs the tests, builds the executable on Windows, checks the Wintun DLL against its SHA-256 digest and publishes the ZIP with a checksum file.

```sh
gh workflow run release.yml --repo whitesuns-eng/Luma-LAN --ref main -f version=1.5.6
```

The version must match Cargo.toml. Use a fresh release number for each publication. Existing release tags are not replaced. [Watch the build](https://github.com/whitesuns-eng/Luma-LAN/actions/workflows/release.yml).

## Stability in 1.2.1

Roster updates run separately from game traffic. A healthy standby can take packets immediately if the selected lane stalls, disappears or builds a backlog. Black Box reports late heartbeat intervals, adapter drops and gaps between delivered data frames. Idle time can also cause a gap.

## What changed in 1.2.2

The following notes describe the earlier 1.2.2 release.

### Standby routes and recovery

Two standby lanes can receive warm-up probes across the existing regional endpoints. Luma favors a different transport when scores are close. Direct connections may share a physical link. With duplication enabled, severe packet loss or jitter can trigger two backup copies. The watchdog closes an unresponsive connection earlier when a healthy alternate exists. During a shared outage it staggers retries.

Black Box automatically records incident phases for isolated stalls, shared outages and recovery. Local adapter and queue drops use peer slot zero. These observations cannot identify the physical cause of an outage. Export from Advanced.

### Routing during play

Active and hot standby probes run every 20 ms, or 10 ms during instability. Cold lanes stay at 40 ms. Smart routing weighs jitter and can leave an unstable lane before the hard timeout. Warm reserves favor a mix of direct and relay paths when available. They may share the same internet connection.

Luma keeps the route for up to six seconds during a shared interruption. During silence it retains up to four recent unfragmented unicast UDP packets per peer for less than 45 ms. The game controls its own session timeout. Faster checks increase control traffic. No extra mode is required.

### Traffic monitor and idle usage

Idle lanes reduce heartbeat frequency after three quiet seconds. Compatible peers can attach a probe to game traffic, merge loss measurements with standby checks and send shorter checks between full-size probes. Older peers keep the original frame formats.

Advanced shows per-network session totals in MiB. Counters include Luma datagrams and successful application stream reads and writes. FEC, fragmentation and duplicate game data count as data. Control includes diagnostic probes, roster traffic and embedded heartbeat bytes. These figures exclude IP, UDP, QUIC and relay framing, transport handshakes and retransmissions.

### Publisher setup

Before a stable release, set the Actions variable LUMA_SIGNING_PUBLIC_KEY to the raw Ed25519 public key (64 lowercase hexadecimal characters). Configure LUMA_SIGNING_KEY as a GitHub Actions secret containing its PEM private key. Never paste the private key in chat or commit it. The manual release workflow only signs on main, verifies the key pair, and publishes the 64-byte .exe.sig alongside the Windows EXE. The signature covers the filename, an LF and the lowercase sha256: digest. This is separate from Windows Authenticode. Preview test keys are discarded.

Inbound lists allow TCP/UDP service ports and matching reply tuples for 120 seconds. With filtering enabled, fragments and other IP protocols are dropped. Tests use synthetic traffic and loopback. Keep the operating system firewall enabled.
