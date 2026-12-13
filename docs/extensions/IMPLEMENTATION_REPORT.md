# A11 implementation checkpoint

6 December 2026. Ownership: `crates/automation/`, `crates/extensions/`, `docs/extensions/`. Product remains a development build. User's instruction to implement supersedes the earlier briefing-only task; existing A00 failures and blocks are preserved.

## Implemented and tested

Automation: rule preview/commit, revisions, digest-based event conflict detection, bounded indexed deduplication, cooldown, rolling windows, ancestry loop prevention, checksum-protected checkpoint and conservative monotonic restore; bounded RSS/Atom parser; manually configured watch folder with stable observations/SHA256/ack; compiled overlapping UTC weekly profile windows. No network request or external action is performed by these modules.

Extensions: optional configured interpreter, original compatibility bridge, bounded JSON-lines codec and legacy result parsing, handshake/capability/request-ID/terminal validation, nullable reported counts, safe result schemes; Windows job object lifecycle/resource limits, hidden process creation, output-limit/timeout/cancellation and process reaping. Interpreter environment is minimized. Process isolation is not a filesystem/network sandbox.

## Results

PASS: automation 9/9 tests; extensions 5/5 ordinary tests plus 2/2 explicitly enabled interpreter fixture tests. All are real local executions on Windows GNU. The latter cover actual original Python fixture result delivery, query encoding, Unicode/name delimiters, process timeout, cancellation and stdout flooding. No existing user search plugin was executed. No browser, application window, mouse or keyboard was used.

Automation tests cover side-effect-free preview before acceptance, repeated commits, ID/content conflict, cooldown/window limits, cycles, stale previews, checkpoint integrity/configuration mismatch, stable watch polling/ack/dedup, hostile XML/resource bounds, RSS and Atom enclosure extraction, UTC calendar precedence/re-entry and explicit rejection of unsupported timezones.

Commands executed without editing the coordinator-owned root manifest:

```powershell
& 'C:\Users\ricca\.cargo\bin\rustc.exe' --edition=2024 --crate-type=rlib --crate-name burstpeer_protocol_v2 crates/protocol-v2/src/lib.rs -o target/a05/libburstpeer_protocol_v2.rlib
& 'C:\Users\ricca\.cargo\bin\rustc.exe' --edition=2024 --test --crate-name burstpeer_automation crates/automation/src/lib.rs --extern burstpeer_protocol_v2=target/a05/libburstpeer_protocol_v2.rlib -o target/a05/automation-tests.exe
& .\target\a05\automation-tests.exe
& 'C:\Users\ricca\.cargo\bin\rustc.exe' --edition=2024 --test --crate-name burstpeer_extensions crates/extensions/src/lib.rs -o target/a05/extensions-tests.exe
& .\target\a05\extensions-tests.exe
$env:BURSTPEER_TEST_PYTHON = 'C:\Users\ricca\AppData\Local\Programs\Python\Python310\python.exe'
& .\target\a05\extensions-tests.exe --ignored --nocapture
```

Both A11 libraries also compiled with `rustc -D warnings` and passed direct `clippy-driver -D warnings`; root Cargo member integration remains pending.

The optional fixture tests are marked ignored in ordinary CI so Python remains optional; they were explicitly run here and both passed. CPU and memory peak effects of job limits were not benchmarked. Named pipes and process jobs worked locally; this says nothing about the separately blocked network sockets or Cargo downloads.

## Open integration and release requirements

- Coordinator adds both crate members to root Cargo and runs integrated Cargo/clippy; ownership was not bypassed.
- Application connects proposals and result selection to commands, stores checkpoints atomically with operation acceptance, registers controls/capabilities and supplies lifecycle cancellation.
- Live feed network/profile enforcement, named timezone/DST support, durable watch/calendar dedup, native notifications and platform isolation for arbitrary plugin networking remain open. No plugin can be advertised safe under a restricted network profile with this runner alone.
- Search compatibility is the documented subset in README; custom download hooks, authentication helpers, SOCKS module and third-party engines are not qualified. The Python helper stub reports unsupported download operations. No third-party scripts/assets were shipped or relicensed.
- Fuzzing, crash-injection and extended soak/performance tests are NOT_RUN. These primitive tests do not establish TC24 end-to-end or a finished program.

There is no base commit because the workspace was not a Git repository. Files remain local; no publication or Library write was performed by this worker. Detailed integration constraints: [README](README.md).
