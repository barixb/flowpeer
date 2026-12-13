# Automation and optional search extensions

These are original Rust libraries awaiting application integration. They never add a torrent themselves. Results and proposed actions must pass through the same application coordinator and policy as manual additions.

## Declarative rules

`burstpeer-automation::RuleEngine` stores bounded rules, previews matching actions, then commits only the exact preview after coordinator acceptance. Rules filter event kind, case-insensitive name text and opaque source ID. Cooldown, rolling-window limits, ancestry-cycle prevention, configuration revisions and request deduplication are enforced. The ledger has SHA256-checked checkpoint/restore; application storage must make operation acceptance and ledger persistence consistent. Deduplication is bounded by the configured history and is not an unlimited exactly-once guarantee.

The RSS/Atom parser accepts ordinary item/entry titles, identifiers, enclosure links and publication text. It rejects DTDs/entities, malformed tags, nested feed items, excessive input/depth/nodes/fields and unsafe URL schemes. It performs no fetch. The application must fetch under its selected network profile and pass decoded UTF-8 data to the parser. Publication text is reported as text, not an invented parsed timestamp.

Watch folder polling reads only a manually configured directory, waits for unchanged size/mtime, bounds entries/file bytes/poll bytes, and deduplicates metainfo bytes with SHA256. A digest is acknowledged only after application acceptance. Reparse/symlink inputs are rejected, but full race-proof Windows handle-based path admission is still a release prerequisite. This module never deletes, moves or executes watched files. Durable acknowledgement history must be integrated with storage. Capped scans report capacity explicitly.

Weekly profile windows currently support explicit `UTC`/`Etc/UTC`. Overlap priority is compiled into segments; re-entering a lower-priority window produces a fresh activation so its profile can be restored. An unmatched period proposes no change; use an all-day baseline window for a default profile. Clock rollback is reported rather than silently repeating actions. Named daylight-saving zones such as `Europe/Rome` return `UnsupportedTimeZone`; IANA/Windows timezone integration remains open. Calendar acknowledgements are currently in memory.

## Python compatibility

Python is optional. `burstpeer-extensions::search_python` requires an absolute interpreter path, absolute `.py` path, explicit enablement and local approval of user-code execution. The core has no interpreter dependency.

The original bridge implements the documented engine class naming, `search` call, category dictionary, `novaprinter.prettyPrinter`, and bounded `helpers.retrieve_url`. Search queries are percent encoded before calling a plugin. Both bridge JSON results and documented seven/eight-column stdout records are accepted. Missing remote counters become optional values; they never become exact swarm counts. `download_file` is deliberately unsupported by this search-only bridge and does not bypass the coordinator. Plugins using other qBittorrent helpers, SOCKS shims, third-party packages, custom download/authentication flows or undeclared assumptions need separate qualification.

No qBittorrent Python helper implementation or third-party search engine is bundled. Interface behavior was checked against the [official plugin documentation](https://github.com/qbittorrent/search-plugins/wiki/How-to-write-a-search-plugin) on 6 December 2026. Individual user-installed plugin licenses remain separate from this code.

The flat JSON-lines protocol is version 1. Each message contains `v`, `kind`, and matching request `id`. A `hello` with `search` capability must precede results; exactly one `done` closes the stream. Duplicate keys, unexpected ordering, mismatched IDs, unsupported nested JSON, invalid counters and unsafe URL schemes fail closed. Limits cover input, each result line, combined stdout/stderr, result count and duration. Stderr is counted but not returned as raw diagnostic text, avoiding accidental cookie/token disclosure in normal logs.

On Windows, child creation uses `CREATE_NO_WINDOW`. A job enforces kill-on-close, bounded process count and per-process memory. The trusted bridge waits for input before loading a user plugin; the Rust parent assigns the process to its job before supplying that input. Timeout/cancellation/output-limit paths close the job and reap the owned process. No mouse/keyboard/window interaction occurs. The process has the user's filesystem and network rights: **this is not a security sandbox**. The parent environment is cleared except OS/temp essentials. Application network binding/proxy restrictions are not enforced on arbitrary Python socket calls; activation under a restricted network profile must be refused until a matching isolation mechanism is available.

## Status and integration

These crates expose available primitives. They are not yet wired to desktop/CLI settings, the application event service, a persistent calendar/watch ledger or a torrent transfer engine. No OS notification backend, external command action, live feed fetch or third-party plugin compatibility matrix has been qualified. The real engine gate and complete release matrix remain open.

The coordinator must add `crates/automation` and `crates/extensions` to the root workspace members. Automation has a local path dependency on `burstpeer-protocol-v2` solely for the shared original SHA256 implementation. No registry dependency is introduced. See [verification](IMPLEMENTATION_REPORT.md).
