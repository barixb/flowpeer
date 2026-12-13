# flowpeer - Windows Preview 8

Aggiornamento del 10 dicembre 2026: disposizione persistente, peer ordinabili con
bandiere, contenuti ad albero, impostazioni per categoria, lingua del setup e
correzioni dei controlli, della mappa e del grafico.
Build di valutazione: il progetto finale completo resta in sviluppo.
Stato e limiti: [Preview 8](docs/FLOWPEER_PREVIEW8_2026-12-10.md).
Le sezioni successive conservano le istruzioni e le evidenze delle preview precedenti.

Il codice applicativo e il motore torrent sono Rust. La prima integrazione usa librqbit 9.1.0, con archivio, comandi e interfaccia originali flowpeer. Il progetto finale resta proprietario.

La build Windows x64 ora riesce: il target Rust x86_64-pc-windows-gnullvm usa LLVM-MinGW gia disponibile nel workspace. Il precedente problema libgcc/libgcc_eh e risolto usando runtime coerenti, senza librerie finte o modifiche globali. I test nativi dell'interfaccia passano headless; nessuna finestra applicativa viene aperta automaticamente.

La prima preview ha superato otto controlli locali di trasferimento nella sessione PowerShell dell'utente. La seconda preview aggiunge selettori Windows, destinazione per torrent con avvio automatico, controlli di spazio e diagnostica, interfaccia semplificata e mappa mondiale con GeoIP locale. Stato attuale e limiti: docs/V2_PREVIEW_2026-12-08.md. Il nuovo eseguibile richiede il proprio rapporto di accettazione; i test headless non equivalgono a collaudo visivo.

## Build

```powershell
.\scripts\build-windows.ps1 -TargetDirectory target/v1-check
```

Output: target/v1-check/x86_64-pc-windows-gnullvm/debug/. Il builder usa due job, non avvia finestre e ripristina le variabili d'ambiente. Prerequisiti e checksum: research/windows-linker-repair/README.md.

## Collaudo locale

```powershell
python .\tests\acceptance-v1\run_acceptance.py --binary .\target\preview-2-binaries\burstpeer-cli.exe --output .\research\v2-preview\nuovo-collaudo
```

La directory output deve essere nuova. Si usano solo la fixture sintetica di 8 MiB e peer Python indipendenti su localhost, con profili separati; qBittorrent non viene modificato. Il rapporto distingue PASS, FAIL e BLOCKED. Verifica download/upload, arresto/ripresa tra processi e due rate per direzione. La riuscita della build e dei test dei moduli non sostituisce questo risultato.

## Preview e limiti

Il desktop offre aggiunta torrent/magnet, avvio/arresto, recheck, cartella scelta manualmente e controlli di velocita disponibili. CLI e desktop invocano gli stessi servizi. I comandi CLI brevi non riavviano automaticamente i trasferimenti; run SECONDS mantiene attivi quelli autorizzati. Ogni profilo ammette un solo processo scrittore.

Prima preview: pubblici V1; limiti finiti 16384..4294967295 byte/s con burst di un secondo o illimitati. Blocco direzionale e burst indipendente non sono supportati. Il motore consente selezione Normal/Skip, con frontend ancora parziale. Torrent privati e SSL sono rifiutati finche le relative politiche non sono integrate. I controlli senza valore effettivo sono richieste salvate, non impostazioni applicate.

V2/hybrid, I2P, SSL, tracker integrato e le altre funzioni concordate rimangono nello scope finale. Installer, benchmark, prove prolungate, revisione visiva/accessibilita e audit finale licenze non sono conclusi. La preview non attribuisce al codice applicativo una licenza open source; le licenze terze restano applicabili.

Riferimenti: docs/engine-v1-adapter.md, research/v1-acceptance/README.md, packaging/windows/README.md, deliverables/BurstPeer_v0.1/README.md.

Seconda preview: otto controlli locali di trasferimento PASS sul nuovo CLI; rapporto research/v2-preview/user-acceptance-2026-12-08/report.json. Vedere docs/V2_PREVIEW_2026-12-08.md per funzioni, hash e limiti del collaudo.
