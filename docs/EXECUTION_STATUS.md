# BurstPeer development execution

On 6 December 2026 the user explicitly authorized complete implementation and all necessary agents. This supersedes the earlier briefing-only instruction D01 for this execution. The original analysis dossier is preserved as the historical baseline.

The user is actively using the computer: no screen, mouse, keyboard, window interaction or GUI launch is authorized for now. Agents use files, code and headless commands only. Builds use two jobs to avoid monopolizing the machine. No qBittorrent profile is modified and no public source release is authorized.

The previous A00 engine gate remains **BLOCKED**. The Rust engine dependencies are absent from cache, Cargo DNS fails and loopback TCP connections return Windows error 10013. Independent, original Rust modules may be developed and checked offline. They must not be presented as a complete torrent client or a passed engine gate. In particular, catalog import and a UI are not proof of payload transfer, speed, resume, v2 interoperability or network privacy.

Current owners:

| Work | Agent / owner |
| --- | --- |
| Shared contracts, then local geolocation and observability | a01_workspace_contracts |
| Engine adapter, network policy and environment diagnosis | a02_engine_network |
| Durable archive, quota journal and payload path safety | a03_storage_recovery |
| Policy, scheduling, transfer control primitives | a05_policy_scheduler |
| Native Rust desktop, pure view model and map rendering | a09_desktop_windows |
| V1/V2/hybrid metadata, hashes and Merkle primitives | a13_protocol_metadata |
| Integration, shared application, CLI, API and deliverable QA | root |

All accepted final-scope features remain requirements. Capability errors and absent observations remain explicit. Third-party notices and final licensing audit remain release prerequisites; the project itself has not been licensed under an open-source license.

Current verified handoff: [integration checkpoint](INTEGRATION_CHECKPOINT.md). Six delegated workers supplied code; service usage limits interrupted part of the parallel work. Root subsequently integrated all crate members, corrected import/recovery regressions and connected application/desktop telemetry and geography. Current result: 135 core tests plus 7 pure desktop-model tests PASS, workspace Clippy PASS; native desktop test startup FAIL and real transfer engine BLOCKED. No agent is assumed to remain active after a service interruption. No promise of unattended work after turn completion is made.

8 December update: that checkpoint is historical. [V1 preview status](V1_PREVIEW_2026-12-08.md) supersedes its build/runtime blockers. Rust gnullvm + verified LLVM-MinGW now links the complete native dependency graph, CLI and desktop. Nine native desktop tests run headlessly. Real engine hashing/corruption/recheck and control/storage tests pass; 152 Rust tests pass across the documented suites. Independent peer traffic acceptance remains BLOCKED in this chat by socket error10013 and requires the prepared one-command test in the user's working local session. No true application window was opened.


## 2026-12-08 - Primo collaudo locale V1 completato
Otto controlli PASS sullo stesso CLI: upload indipendente, quattro rate, distinzione dei rate e ripresa con misura indipendente dei byte mancanti. Vedere docs/V1_PREVIEW_2026-12-08.md e research/v1-acceptance/combined-local-v1-2026-12-08.json. GUI non aperta; interoperabilita pubblica non qualificata.


## 2026-12-08 - Seconda preview Windows
Interfaccia semplificata, selettori nativi, destinazione per torrent con avvio automatico, controlli spazio e cause errore, mappa mondiale e GeoIP locale implementati. 155 test workspace senza engine PASS, Clippy completo PASS, suite locale indipendente 8/8 PASS sul nuovo CLI. GUI e popup non aperti; richiesta HTTPS reale non collaudata. Vedere docs/V2_PREVIEW_2026-12-08.md.

## 2026-12-09 - Ripresa autorizzata, Preview 3 e installer

L'utente ha autorizzato esplicitamente l'uso del computer per completare il
programma e produrre l'installer. Questo supera il precedente divieto di aprire
finestre. La finestra della Preview 2 si avvia; il controllo dello schermo e
scaduto attendendo l'autorizzazione dell'ambiente. Non si dichiara un collaudo
visivo eseguito. Nessun profilo qBittorrent e stato modificato.

Lingua/tema/scala/pannelli persistenti, nuovo stile egui nei due temi, riepiloghi
velocita, selezione file effettiva persistente, contatori verificati per file,
profilo delle installazioni separato dal programma, risorse icona/versione e
messaggi di errore di avvio sono implementati. Workspace: 176 PASS, 3 ignorati;
Clippy workspace/all-targets senza warning. Dieci controlli indipendenti PASS:
otto di trasferimento/rate/ripresa piu tracker HTTP e magnet/BEP 9, solo dati
sintetici e localhost. Installer Inno Setup per utente, compilatore ufficiale
verificato utilizzato in modalita portable. Rapporti e limiti nella documentazione
Preview 3 e in research/installer-qualification. Il prodotto finale resta aperto.
