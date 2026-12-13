# V1 application acceptance

This suite drives the actual `burstpeer-cli` and `Application` through separate Windows processes. Its counterparty is the original standard-library Python BitTorrent V1 peer in `research/backend-qualification/scripts/wire_peer.py`, whose digest is recorded with each run. It uses only the project's synthetic 8 MiB V1 torrent, loopback peers, generated output profiles, and no public discovery. It does not open a window or touch personal profiles.

From a normal PowerShell in this checkout, after building the CLI:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify-v1-acceptance.ps1 -Binary .\target\integration\x86_64-pc-windows-gnullvm\debug\burstpeer-cli.exe
```

Pass `-Binary` if the build uses a different output path. `-Output` chooses a new run directory; it must not already exist. Reports and command transcripts remain in that directory. The script never deletes them. Exit codes: **0 PASS**, **1 FAIL**, **2 BLOCKED by host/network policy**. A denied localhost probe prevents all payload acceptance tests and must not be interpreted as product failure or success. Build status and this runtime result are separate.

The report covers:

- Actual CLI import, persistent manual peer, start, four-second partial download, clean process exit, stop in a second process, then start/resume in new processes. Verified bytes must survive; the final file must match fixture SHA-256. Recovery is a full piece recheck, not a claim of native fastresume.
- Full application upload to the independent Python downloader. The downloader validates every received block against the fixture, all final piece SHA-1 hashes and the final SHA-256.
- Upload and download limits at 524,288 and 1,048,576 bytes/s. Upload uses repeated requests for eight seconds and counts payload received by the independent peer. Download samples the application's payload-received counter for seven seconds, also recording the independent seed's transmitted count, which can include socket/read-ahead pipeline.
- Rate measurement discards the first two seconds. The window must span at least three seconds and achieve at least 65% of its requested rate. Its ceiling allows one second of configured rate plus sixteen outstanding 16 KiB blocks at a window boundary, with 5% timing tolerance. Each direction must also distinguish the two rates by a measured ratio between 1.4 and 2.8. Reports contain raw timestamps, byte counts and exact budgets. These are bounded payload-window observations, not strict instantaneous wire-bandwidth guarantees.

Every application child is created with `CREATE_NO_WINDOW`. Normal CLI commands have a 30-second process timeout. The seed `run` process is bounded to 15 seconds and the harness only terminates processes it created. Wire reads have their own socket timeouts. Existing fixture and user files are never removed.

## Observed host limitation, 2026-12-08

In the current managed chat process, Python successfully bound `127.0.0.1` but its client connect was denied immediately with `PermissionError: [WinError 10013]`. No public network connection was attempted. This demonstrates host policy blocking the acceptance probe; no interoperability, restart or rate PASS is claimed from that observation. The same suite is ready for execution in the user's independently permitted local command environment.

Offline verification: `python -m unittest discover -s tests/acceptance-v1 -p test_evidence_criteria.py -v` passed three criteria checks. Those checks confirm that stalled, short and uncontrolled high-throughput evidence cannot satisfy the rate verdict; they are not engine or interoperability tests.
