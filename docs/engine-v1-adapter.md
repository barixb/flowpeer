# Windows V1 adapter review — 2026-12-08

`crates/engine/src/live.rs` wraps the published Apache-2.0 `librqbit = 9.1.0` core. Protocol and payload I/O belong to that core; the application owns its durable catalogue and stable torrent IDs. `OfflineEngine` remains available unchanged. Existing provenance and license material remains in `research/backend-qualification/third-party/` and `sources/LICENSE.txt`; no qBittorrent implementation was copied.

## Available controls

- Start, pause/stop, restart, forced full recheck, catalogue removal without deleting payload, and explicit IP peers. Adding peers while running restarts/rechecks the torrent so upstream can consume its initial-peer list.
- Session download/upload limits use upstream live setters. Torrent limits use `AddTorrentOptions::ratelimits`; changing them restarts/rechecks an existing torrent. Session and torrent ceilings both apply.
- Finite limits accept 16,384 through 4,294,967,295 bytes/second and a burst equal to one second of that rate. Unlimited is supported. Blocked, smaller limits, custom bursts, and other scopes return `UnsupportedCapability` before changing limits. Upstream acquires a complete 16 KiB block against its governor bucket, which is why a 1,024-byte/second bucket cannot work. The 524,288-byte/second session fixture and the rejected 1,024-byte/second fixture therefore exercise different genuine capabilities.
- File selection supports Normal/Skip, validates metadata revision and indices, and applies upstream `only_files` with a restart/recheck. Low/High priorities are explicitly unsupported.
- Queued operations can be cancelled. A worker atomically marks an operation noncancellable when execution starts; individual running operations cannot be cancelled. Shutdown interrupts in-flight async waits, cancels remaining queued work, stops the session, and joins the worker or reports a typed timeout.
- Snapshots expose measured upstream payload bytes, upload/download speeds, connected peer count, per-file verified progress aggregated into full/selected byte totals, lifecycle and requested/effective ceilings. Byte totals remain monotonic across pause/resume and recreation. Rechecking can lower verified progress. Polling snapshots does not enqueue unbounded telemetry.

## Boundaries

All submissions reserve bounded terminal event slots and command bytes. No application state mutex is held across an upstream await. Cancelled queued operations remain nonterminal in history until their worker turn publishes the terminal event, so history eviction cannot lose an accepted completion. Session-wide changes and removal invalidate snapshots.

Start uses the immutable metadata validated during import, rather than reopening an arbitrary modified source file. Magnets resolve in list-only mode before validated metadata opens payload storage. Resolved metadata is checked against the catalogue byte budget. Restoring a catalogue revalidates full aliases and preserves the application ID; transfer start rechecks existing payload.

An original `TorrentStorage` bridge routes upstream payload I/O through the existing BurstPeer `PayloadStore`: checked Windows ancestry guards, relative-layout validation, reparse-point/hardlink refusal, and checked final-file opens on each read/write. Existing files of an unexpected length fail without truncation. This first adapter prepares the full layout, including files excluded from transfer; selection controls transfer and verified totals, not disk provisioning. It does not expose payload deletion.

Private torrents are rejected until tracker-authorized peer admission is integrated. SSL torrent transfer, V2-only transfer, custom piece strategies, file priorities beyond Normal/Skip, I2P, payload deletion, movement/rename and other unintegrated commands are unsupported. Public PEX is automatic upstream and truthfully reported experimental; it has no independent adapter switch. DHT, trackers and LSD reflect the configured upstream transports, with qualification still pending. The isolated fixture disables trackers, DHT, multicast discovery and port mapping; the control-only fixture also disables the TCP listener.

## Verification

Source review used the cached published upstream implementation (`limits.rs`, `session.rs`, `torrent_state/mod.rs`, and `torrent_state/live/mod.rs`). The repaired Windows `x86_64-pc-windows-gnullvm` target compiled and ran the real engine tests. Results in `engine-v1-tests-2026-12-08.txt`: 10 unit tests passed; three control/storage integration tests passed; one hardlink test is explicitly ignored because the managed environment denied test setup with Windows error 5. That test is **BLOCKED, not passed**; initial evidence is retained in `engine-v1-tests-initial-hardlink-blocked.txt`. Run it with `--ignored` in a permitted filesystem environment.

The socket-free verification test actually hashes the 8 MiB seed fixture, corrupts its first byte, rechecks and observes exactly one 65,536-byte piece lose verification, restores the content, and rechecks to full seed. The other passing integration tests exercise genuine session/torrent limit setters, selected/skip files, metadata revisions, private-torrent rejection before payload creation, stable-ID restore, shutdown, and refusing mismatched existing content without truncating it.

Reproduce the passing suite after sourcing `scripts/windows-toolchain.ps1` and calling `Set-BurstPeerWindowsToolchain`:

```powershell
cargo test --offline --locked --jobs 2 --target-dir target/v1-check -p burstpeer-engine --lib --test live_controls -- --test-threads=1
```

The current managed environment denies loopback TCP connect with Windows error 10013 even where bind succeeds. Successful compilation or control-only tests do not establish payload transfer. The existing real upload/download/stop/resume/recheck fixture must run in an environment permitting its local sockets; it must not be reported passing here without actual transfer evidence.

`engine-v1-transfer-blocked-2026-12-08.txt` records the actual attempt: the unsupported-limit test passed and the payload fixture failed its explicit loopback permission preflight with error 10013. Payload exchange, measured throttling, tracker interoperability and full A00 qualification remain unverified here.
