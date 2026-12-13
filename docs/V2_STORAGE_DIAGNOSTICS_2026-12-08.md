# Second preview: destination capacity and engine diagnostics

## Read-only observation of the reported failure

The saved application catalog was decoded without opening its Store writer and without starting the torrent. Only metadata and expected-file sizes were inspected; payload contents were not read or modified.

The failing multi-file torrent declares 29 files totaling 148,603,182,386 bytes (about 138.4 GiB). The selected C: destination had 6,272,806,912 bytes free (about 5.84 GiB) at inspection. The longest expected full path was 146 characters, making the Windows 260-character limit an unlikely cause in this particular case.

Five expected files existed, totaling 21,474,836,480 bytes. One had a different length from its declared torrent length. Twenty-four files were missing and required another 121,759,636,786 bytes. These observations strongly support insufficient destination space and partial provisioning. The old implementation discarded the actual exception, so its original OS error cannot be recovered or claimed as conclusively identified.

No files were deleted, truncated or relocated. To retry this torrent, select an ordinary folder on a drive with enough free space. Existing partial or unrelated files with different lengths remain protected from silent truncation.

## Changes

- Before creating new payload files on Windows, query free bytes available to the current user with `GetDiskFreeSpaceExW`, including quotas. Count required lengths for missing files and refuse provisioning with a structured `DiskFull` error when the destination is too small. This is an observation, not a reservation against other writers.
- Validate existing file identity, ancestry, link policy and length before crediting its existing allocation. A length conflict remains a `PathConflict` and does not trigger a destructive repair.
- Preserve typed storage/OS causes through the upstream `anyhow` chain. The UI receives actionable messages for capacity, permissions, file sharing, long paths, filesystem file-size limits and unavailable files.
- Never forward arbitrary upstream error text: it can contain tracker credentials, magnets and private paths. Unknown untyped failures explicitly remain unknown.
- Keep a per-torrent structured storage fault for asynchronous errors; upstream's string-only status no longer removes the typed cause.

## Verification scope

The capacity regression test declares a synthetic 1 EiB file plus a tiny file, then verifies rejection before any nested directory or payload file is created. It does not allocate a huge sparse file or fill a disk. Other tests cover exact required/available diagnostics and removal of tracker secrets from error context.

Windows gnullvm verification completed: engine library 11 PASS; storage library 2 PASS; storage recovery integration 20 PASS, including the oversized multi-file preflight; engine live controls 3 PASS and 1 existing hardlink test ignored because the managed environment denies its setup. The controls reverify real 8 MiB seed data, a corrupt piece, saved controls and rejection of mismatched existing files without truncation. Integration logs: `docs/v2-storage-tests-2026-12-08.txt` and `docs/v2-engine-controls-tests-2026-12-08.txt`.

The reported user torrent is not started by these checks. Download success for that torrent is not claimed.
