# A05/A06 — policy, scheduling and transfer control

6 December 2026. Original Rust application code; no qBittorrent implementation was copied. The user authorized implementation after the briefing-only baseline. These primitives do not pass the blocked A00 transfer gate.

## Delivered behavior

`burstpeer-policy` uses and reexports the shared contract `Direction`, `RateLimit` and `Scope`. `PolicyResolver::resolve` preserves requested limits, intersects every independent parent/group/rule/resource cap, applies zero quota and network denial before queue forcing, validates weights and reports deterministic reasons. Finite rates use `NonZeroU64`. `SeedingRule` evaluates integer ratios, monotonic durations and complete-torrent state; selected-subset completion is not treated as full seeding.

`burstpeer-scheduler` supplies hierarchical token reservations, cancellation/refunds, partial consumption and revocation when a limit changes. Nanoseconds are monotonic caller-supplied values; fractional token credit uses integer `u128`. Only touched buckets are refilled. `BoundedQueue` limits both bytes and message count, returns rejected ownership and reports oldest age and rejections. `DeficitScheduler` implements weighted deficit round robin with bounded queued bytes/messages and explicit removal for cancellation.

`burstpeer-transfer-control` supplies file selection, piece exclusions/pin/priority/deadline, rarest/sequential/window strategies, block request admission, duplicate-limited delayed endgame, timeout/disconnect cancellation, exact block-to-file accounting and upload regular/optimistic slots. Peer IDs are `u128`, matching shared connection identity without truncation. Selected files are indexed per piece; chosen-block accounting uses ordered file ranges. Picking uses a streaming minimum without allocating a candidate list. Exclusion returns completion conflicts and cancellation work. Received data does not increase verified counters until the engine supplies a successful cryptographic result. Failed hashes reset the piece. Upload seed mode chooses least served peers with weights; download mode ranks recent contribution, with an optimistic round robin slot.

## Integration obligations

- Register all desired parent/group/torrent/peer budgets, then call `reserve` immediately before payload admission. Check `is_active` before draining a transport queue; a limit update returns permits that must be canceled. `finish` reports actual consumed payload; `cancel` refunds unused reservations.
- Token accounting limits admitted payload. Already buffered transport/kernel data cannot be recalled. The eventual wire overshoot bound depends on queue/in-flight limits and must be measured by the real engine. Holding valid permits and sending them together later is not a proof of a wire rate ceiling.
- Persist quota reservations in the storage ledger before granting bytes. This in-memory rate manager is not a durable quota implementation.
- Acquire download budgets before transmitting block requests, and upload budgets before accepting payload into a transport queue. Cancel the picker request if budget acquisition fails.
- Perform actual v1/v2 integrity checks in the engine before `apply_hash_result`. This crate never claims that a boolean supplied by a caller is independent validation.
- UI and application expose settings only with the corresponding engine capability. These are available primitives, not demonstrated on-wire controls.

## Verification

Windows GNU, Rust/Cargo 1.100.0. Command:

```powershell
& 'C:\Users\ricca\.cargo\bin\cargo.exe' test --offline -p burstpeer-policy -p burstpeer-scheduler -p burstpeer-transfer-control --target-dir target/a05 --jobs 2
```

PASS: 20 tests (policy 4, scheduler 8, transfer-control 8), including 10,001 clock ticks proving admitted bytes stay within initial burst plus accrued credit; failed child admission cannot consume a parent; cancellation/refunds and reservation-capacity rejection; lazy refill of untouched buckets; selected empty files do not request neighboring content; block reconfiguration invalidates permits; 1:3 fairness without starving the low-weight flow; shared-piece attribution; bounded endgame/cancel; full-seed versus selected completion; upload slot exclusion and rotation. No tests open a window or interact with the user's screen.

PASS: `cargo clippy --offline -p burstpeer-policy -p burstpeer-scheduler -p burstpeer-transfer-control --target-dir target/a05 --jobs 2 -- -D warnings` (owned code clean; unrelated workspace manifest lint-inheritance warnings remain outside this ownership).

BLOCKED/NOT_RUN: traffic effect, private peer wire correctness, swarm interoperability, super-seeding, 60-second saturation, CPU/MiB and real I/O tests. Picker currently scans working piece/block state and is not qualified at multi-million-block scale; further indexing and profiling may be needed. Flow and bucket registration metadata is caller-owned and must also have a configured service-level ceiling. Calendar/timezone quota resets and durable rule state belong to storage/application. No existing product state is migrated.

No commit exists because this workspace is not an initialized Git repository. Files are confined to assigned crate/doc ownership. No publication or final-license clearance is implied.
