# Luma LAN 1.6.0 preview

[Windows x64](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52025136112/artifacts/17942043961) · [Linux VPS package](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52025136129/artifacts/17941769670) · [Test logs](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52025136122)

Preview artifacts require GitHub sign-in and expire after 30 days. The production channel is still 1.5.1. Test with all devices and any private directory on the same preview. Keep a copy of the previous profile and VPS policy. If a stable release later has the same version, install the stable ZIP manually.

## Changes and operating limits

- Routing reacts to jitter, loss and backlog. An active lane can hand off packets early when the standby has recent replies. A six-probe loss window raises parity protection quickly, then the extra protection decays. Direct and relay paths can still share one physical link.
- Advanced settings include an optional HTTPS [update mirror](vps/MIRROR.md). The updater tries the configured mirror if the normal source fails or has no newer version. A mirror can keep serving synchronized files during a GitHub outage. The client resumes a broken EXE transfer with Range requests up to three times within a check. No download survives a process exit. Repair re-downloads a signed stable executable and cannot downgrade this preview to 1.5.1. A failed file swap or failed on-disk verification triggers rollback. There is no separate supervisor to recover a later startup crash.
- Advanced diagnostics show P2P or relay status, UDP/NAT mapping observations, likely route problems, up to 1,800 one-second connected samples and a two-second peer delivery test capped at 8 Mbit/s. These are estimates, not ISP speed or a proven cause of an outage.
- Rooms retain device address reservations and resolve duplicate requests. A changed assignment reconnects the adapter. Multiple enabled rooms rejoin at startup if their virtual subnets differ. Last-seen times are local observations with minute resolution. Connected coordinators with matching rule fingerprints can yield to the smaller member number on lane zero. Isolated partitions without a shared path or with divergent policies cannot safely reconcile automatically. Use a pinned directory for authoritative membership.
- Background redraws slow down when unfocused with the HUD off. Idle lanes send fewer probes. Existing combined control/data probes stay enabled for compatible peers. Optional mobile mode slows standby checks and directory sync and suspends parity on clean paths. This can delay fault detection. CPU savings were not benchmarked.
- Owners with device approval enabled can issue a single-use 15-minute or 24-hour admission link. Confirm issuance before copying it. The invite grants approval for one identity, so send it privately and share the room password separately. Expiration controls admission, not session length. The coordinator records the last 32 administrative actions. Per-device inbound port lists replace the general rule for that sender. An empty list restores the general rule. All peers must enforce the same policy.
- Each directory limits incoming membership requests to 40 per endpoint per minute before signature checks. This limits repeated online requests from a single endpoint. It cannot stop endpoint rotation or offline password guessing. Use a long random room password. Single use is enforced per authoritative directory, not across competing coordinators.

## Comparison

Tested [d97612b](https://github.com/whitesuns-eng/Luma-LAN/commit/d97612b9b890f3ce007c681d663da4bdf16192be) against tag v1.5.1. [Baseline job](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52025136122/job/160858298840) · [Candidate job](https://github.com/whitesuns-eng/Luma-LAN/actions/runs/52025136122/job/160858298447).

Virtual-time native routing used 30,000 packets at 50 Hz over ten minutes, with four five-second outages beginning at 120.005, 240.015, 390.025 and 570.035 seconds. Worst pause is the longest lost run times 20 ms. Recovery measures the first successful send after connectivity returns. No real network was disabled.

| Scenario | Lost 1.5.1 → 1.6.0 | Worst pause (ms) | Extra copies |
| --- | --- | --- | --- |
| Healthy, either duplication setting | 0 → 0 | 0 → 0 | 0 → 0 |
| Primary lost, duplication off | 8 → 6 | 40 → 40 | 0 → 0 |
| Primary lost, duplication on | 4 → 4 | 20 → 20 | 12 → 10 |
| All paths lost, duplication off | 1000 → 1000 | 5000 → 5000 | 0 → 0 |
| All paths lost, duplication on | 1000 → 1000 | 5000 → 5000 | 11 → 11 |

All-path recovery times in both versions were 15, 5, 15 and 5 ms, determined by the send schedule. Without duplication, the four primary-path pauses changed from 40/40/40/40 to 20/40/20/40 ms. The secondary fixed-cadence harness also ran. Its primary-path losses fell from 6 to 4 without duplication and remained 2 with duplication.

### Live loopback

Separate GitHub Windows runners used four local Iroh connections, a five-second warmup, about 20 seconds idle and about 20 seconds of 256-byte traffic at 50 packets/s in each direction. Counters cover application-level bytes at one endpoint, up plus down, excluding lower-layer headers. MB/h is bytes divided by elapsed milliseconds times 3.6. No mobile mode. One run per version cannot establish a latency improvement.

| Metric | 1.5.1 | 1.6.0 |
| --- | ---: | ---: |
| Idle bytes / ms | 35,420 / 20,003 | 24,536 / 20,002 |
| Active bytes / ms | 1,138,692 / 20,006 | 1,134,629 / 20,005 |
| Active control bytes | 84,576 | 85,307 |
| Idle MB/h | 6.37 | 4.42 |
| Active MB/h | 204.90 | 204.18 |
| Active control MB/h | 15.22 | 15.35 |
| One-way p50 / p95 (ms) | 0.650 / 1.159 | 0.690 / 1.117 |
| Delivered | 2000 / 2000 | 2000 / 2000 |

Windows completed 38 standard tests plus separate running-image and signature tests. Defender reported success on the EXE and DLL. Linux completed six tests and synchronized a signed stable release twice to a disposable directory. No real VPS deployment, public WAN, physical adapter, game session or manual GUI test was performed.
