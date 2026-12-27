# Luma LAN 1.7.0 preview

[Windows x64 ZIP artifact](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52029340405/artifacts/17943512661) · [Linux VPS package](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52028581179/artifacts/17942379345) · [Source tested](https://github.com/whitesuns-eng/Luma-LAN/tree/c7f12ef569fc96885984a64178384d863282bd4d)

GitHub Actions artifacts require sign-in and expire after 30 days. This is a candidate build. Stable clients will not be upgraded to this branch. Exit via the tray, keep your previous folder and profile backup, and extract the complete ZIP into a separate folder. Retain the Wintun DLL. Use matching builds on every PC and on any private VPS. If a stable 1.7.0 appears later, install that ZIP once to replace this preview.

SHA-256 of the inner Windows ZIP: `496831603771E3FF6DF5A8A81831D963B6A6F6EB3587299C224DA5842139E2EC`.

## Using the new controls

Open Settings → Advanced (Настройки → Дополнительно). Existing room names, local aliases and one-click IP copying remain available. No chat or avatars.

1. **Connection stability.** Smart routing tracks changes in path scores and can hand off packets to a healthy backup before the watchdog declares failure. Burst duplication now focuses on short packets (up to 96 bytes) and UDP up to 768 bytes. It cannot infer game semantics from encrypted traffic. Jitter buffering considers observed transport jitter and reorder events. The adapter scheduler paces large bursts while prioritizing small UDP packets.
2. **Room continuity.** Each peer keeps previously admitted endpoint addresses and membership rules in its Windows-protected profile. Stable, room-specific endpoints help known peers reconnect across coordinator interruptions. A pinned directory remains authoritative. Compatible connected coordinators compare rule fingerprints on multiple paths and yield to the lower address. Conflicting policies or completely isolated partitions still require explicit reconciliation. This cannot migrate a game server.
3. **Transport.** The inbound Wintun queue drains up to 32 packets per batch. Ordinary unicast and single-lane sends avoid redundant vector clones. Wintun and packet framing still require copies. Tokio schedules tasks across a pool sized from available CPU parallelism. Two lanes prefer the OS-selected IPv4 source and rebind on a change. Wildcard lanes remain available. This does not benchmark or bond physical adapters.
4. **Files and notifications.** Under the network controls, owners can grant file sending to a device. Select a connected peer in diagnostics, verify the displayed fingerprint and enter an absolute local path. File offers expire after 60 seconds. Only accept trusted files. Received files are checked with BLAKE3, saved with a generated .bin name in %LOCALAPPDATA%/LumaLAN/Received and never opened automatically. The sender and receiver buffer up to 128 MiB each. Confirm the original type separately. Windows can suppress tray notifications through its notification settings.
5. **Safety.** Keep approval enabled to review new devices. Port rules and separate file-sending and forwarding rights are configured per device. The client blocks common Windows service ports by default in the tunnel (135–139, 445, 3389, 5355, 5985–5986) and drops fragmented TCP/UDP that cannot be checked. This is a limited filter, not a firewall replacement. Ten blocked packets from one peer in a minute trigger an advisory. Legitimate traffic can trigger it.
6. **Lab.** Expand Лаборатория сети before or after joining a room. Adjust loss, delay, jitter, outage duration, bandwidth cap and whether both paths are affected. Run the 30-second offline model. It feeds simulated packets through the forwarding decision code and reports missing packets, worst consecutive-loss interval, p95 delivery time and extra copies. It does not modify live Windows traffic or simulate the full transport.

### Optional participant relay

All three parties must enable the relay setting. The owner must grant the intermediary relay rights unless it is the owner. The switch is global across your connected rooms. Use only with trusted users. The intermediary can read forwarded game packets. Only small unicast UDP packets up to 960 bytes are eligible, and only when no usable regular lane is available. The client ranks advertised candidates by combined path score. Each packet is origin-signed, limited to a single hop and checked for recent replay. Clocks should be synchronized to within five seconds. Isolated rooms disable this path. Files are never sent through this relay.

### Update recovery

When installing a newer signed release, the updater tries to obtain the previous executable's detached signature. If the running binary matches it, Luma arms a protected receipt. Two failed starts before 30 seconds cause a verified backup to be restored on the next launch. Restart again after the recovery message. The failing digest is skipped during automatic checks. A clean exit clears the counter. This requires an upgrade made by a compatible updater and a signed prior image. It cannot handle failures before entry into the application or unsigned manual installs. No production update was issued in this preview.

## Verification

[Windows checks](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52029340405) passed 45 regular tests plus running-image and signature checks. Five other optional tests remained skipped. An isolated three-peer Iroh test delivered a 64 KiB file after consent and relayed UDP between the disconnected endpoints. A temporary signed fixture verified recovery after two simulated early failures. Microsoft Defender returned exit code 0 on both files. [Linux CI](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52028581179) passed 7 tests. No production VPS deployment, manual UI session, live game, physical adapter, WAN performance test or independent security audit was performed.

### Four five-second outages

[Original comparison](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52029340513) uses the tested 1.6.0 commit d97612b9b890f3ce007c681d663da4bdf16192be. The main virtual-time scenario runs 30,000 packets at 50 Hz over ten minutes. Four five-second failures start at 120.005, 240.015, 390.025 and 570.035 seconds. The loss pause is the longest consecutive run of missing packets multiplied by 20 ms. The two-lane test does not use a third peer as a relay.

| Scenario | Missing 1.6 → 1.7 | Worst pause (ms) | Extra copies |
| --- | ---: | ---: | ---: |
| Healthy, either setting | 0 → 0 | 0 → 0 | 0 → 0 |
| Primary lost, duplication off | 6 → 2 | 40 → 20 | 0 → 0 |
| Primary lost, duplication on | 4 → 2 | 20 → 20 | 10 → 8 |
| Both paths lost, duplication off | 1000 → 1000 | 5000 → 5000 | 0 → 0 |
| Both paths lost, duplication on | 1000 → 1000 | 5000 → 5000 | 11 → 11 |

During primary outages the four loss intervals without duplication changed from 20/40/20/40 ms to 0/20/0/20 ms. With both routes down, the first packet after connectivity returned was delivered in 15, 5, 15 and 5 ms in both versions, reflecting the send schedule. The secondary fixed-cadence scenario reduced primary-path losses from 4 to 1 without duplication and 2 to 1 with duplication.

### Live loopback

Both versions ran over four Iroh connections, with a warmup, about 20 seconds of idle time and about 20 seconds of active 256-byte traffic at 50 packets/s each way. Traffic combines application upload and download at one endpoint and excludes lower transport and physical headers. Hourly values are extrapolated in decimal MB. The initial runs on separate Windows runners delivered all 2,000 packets each, but p50/p95 changed from 0.376/0.596 ms to 0.650/1.174 ms. Idle traffic changed from 4.42 to 3.35 MB/h. We repeated the tests on one machine to reduce runner variation.

[Paired six-run workflow](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52030004810) used one Windows runner and the same loopback workload with the standard monotonic clock. Versions ran in order A B B A A B. The table shows medians of three run-level measurements per version. Do not interpret these tiny latency differences as a reliable WAN prediction.

| Metric | 1.6.0 | 1.7.0 |
| --- | ---: | ---: |
| Idle MB/h | 4.41 | 3.36 |
| Active MB/h | 202.65 | 188.24 |
| Active control MB/h | 15.26 | 15.37 |
| One-way p50 ms | 0.939 | 0.948 |
| One-way p95 ms | 1.665 | 1.710 |
| Delivered across 3 runs | 6000/6000 | 6000/6000 |

Idle traffic fell 23.7% and total active traffic fell 7.1%. Active control traffic rose 0.7%. The target of under 3 MB/h idle and the target of zero primary-path losses were not reached. The worst primary-path interval with duplication disabled reached the 20 ms goal in the native scenario.

Raw samples in test order:

```csv
version,active,elapsed_ms,up_bytes,down_bytes,control_bytes,datagrams,sent,received,p50_us,p95_us
1.6.0,false,20000,12919,11587,24506,2678,0,0,0,0
1.6.0,true,20003,566267,564662,84991,15268,2000,2000,903,1602
1.7.0,false,20001,10206,8458,18664,1428,0,0,0,0
1.7.0,true,20007,526631,525468,85403,14960,2000,2000,951,1656
1.7.0,false,20000,10233,8465,18698,1438,0,0,0,0
1.7.0,true,20015,526406,520151,85501,14973,2000,2000,948,1710
1.6.0,false,20007,12914,11574,24488,2676,0,0,0,0
1.6.0,true,20003,561084,563720,84788,15216,2000,2000,952,1665
1.6.0,false,20011,12881,11576,24457,2666,0,0,0,0
1.6.0,true,20001,563883,562018,84757,15274,2000,2000,939,1673
1.7.0,false,20014,10223,8475,18698,1434,0,0,0,0
1.7.0,true,20003,510440,514623,85157,14814,2000,2000,933,1736
```
