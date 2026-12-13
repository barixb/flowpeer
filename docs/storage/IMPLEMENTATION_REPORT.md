# A03 storage implementation

6 December 2026. Local workspace `E:\burstpeer`, no Git base available. This is implemented storage code, not a claim that the torrent engine or complete product is qualified.

## Implemented behavior

`burstpeer-storage` uses Rust standard library only. Application records are an opaque, ordered KV archive with detached optimistic transactions, conditional revision commits, bounded records/bytes and revision-stable pagination. Dropping a transaction rolls it back. A transaction cannot be committed to another archive instance. A Windows exclusive file handle permits one writer and is released by the OS after process termination.

Each commit publishes a new immutable `state-N.bps` generation after flushing its complete contents. Windows publication calls `MoveFileExW` with WRITE_THROUGH and without REPLACE_EXISTING. The envelope includes schema, revision, record count, lengths and CRC-64/ECMA-182. CRC is corruption detection, not cryptographic authentication. Generation retention defaults to three, minimum two. Incomplete `.pending-` files never become state and are cleaned only after obtaining the writer lock. Corruption in the newest committed generation fails closed rather than silently reverting acknowledged quota usage. Errors cleaning old generations are reported separately after a successful commit.

Quota reservations and typed operation journal entries share the same transaction as application changes. Payload authorization must follow the successful reservation commit. Unsettled reservations remain spent across crashes. Idempotent settlement can refund unused bytes only after transport has stopped using the reservation. Period IDs are monotonic; the caller owns timezone/calendar period calculation. Operation terminal states cannot revert to nonterminal states.

Verified standalone backup is supported with create-new behavior. Schema 1 is explicit; future versions are rejected pending an actual migration implementation. No automatic import of qBittorrent settings exists.

The separate payload component validates the whole logical file layout before creating files, maps global ranges across file boundaries, creates missing files without truncating existing content, limits individual I/O to 8 MiB, and distinguishes write acknowledgement from flush acknowledgement. It never labels data BitTorrent-verified; the protocol/engine owns expected hashes. Existing data may be opened only via an explicitly supplied layout for recheck.

Windows paths reject traversal, rooted/drive/ADS paths, device names, trailing dots/spaces, case aliases, file-directory collisions, combining-mark ambiguity and bidi controls. Precomposed Unicode is supported. Root ancestry and operation parents are held with directory handles denying delete sharing; reparse points and payload hard links fail closed. Conservative uppercase folding may reject more paths than NTFS itself does. Unicode combining forms are refused because std does not implement full Unicode normalization.

## Validation

`cargo test -p burstpeer-storage --offline --target-dir crates/storage/target-cargo` completed successfully: **1 unit test + 19 integration test entries, 0 failures**. One integration entry is the subprocess fixture; the real parent test kills it after an acknowledged commit and verifies lock recovery plus quota preservation. No windows were opened.

PASS: CRC reference vector, persisted commit/reopen, rollback, second-writer refusal, optimistic conflict, transaction origin check, ignored pending generation, corruption/truncation refusal, schema refusal, conservative quota/idempotency/settlement, operation+mutation atomic record set, verified backup/no overwrite, bounded pagination/history/value count, Windows path alias/device/traversal refusal, hardlink refusal, range mapping, no truncation of existing user content, payload write/flush semantics, actual process termination recovery.

NOT_RUN: physical power-loss and disk-full fault injection, junction replacement race stress, filesystem/hardware durability under failing devices, cross-volume move recovery, registry/engine checkpoint interoperability. No engine resume is written by this crate; the engine retains sole checkpoint ownership. Redb has not been adopted or represented as installed. The append-generation backend trades bounded full-state commit work for offline reproducibility; high-volume history belongs in a separate bounded telemetry store, not per-block snapshots. Historical quota reservation/journal retention must be managed by the application before record budgets are exhausted.

## Integration

Root workspace member: `crates/storage`; package `burstpeer-storage`; no dependencies. Public API is exported by `src/lib.rs`. Domain/application adapters may map opaque records and error types without exposing backend cursors. `Store` must remain a single owner; callers may protect it using a mutex if sharing is needed. The payload component is independent. Main files: `src/archive.rs`, `src/path.rs`, `src/payload.rs`, `src/checksum.rs`, `tests/recovery.rs`.

This delivery implements the independent storage foundation. The full A03 release gate remains open for the explicitly listed missing move/fault/engine checks.
