# A01 — implementazione dei contratti

6 dicembre 2026. Ownership iniziale: Cargo.toml, rust-toolchain.toml, crates/contracts e docs/contracts. Cargo.toml è stato restituito al coordinatore per l'integrazione dei membri. Il workspace non aveva repository Git/commit base; nessuna pubblicazione esterna effettuata.

Realizzati tipi di dominio, ID separati, hash v1/v2/hybrid completi, sorgenti oscurate, stati separati, capability e risorse, metriche con qualità/assenza, rate richiesto/effettivo, comandi/operazioni/eventi, validazione snapshot e sequenza, porte motore/storage/quote/GeoIP. Il codice non contiene dipendenze terze, unsafe o codice qBittorrent. La licenza del progetto non è stata impostata a MIT/Apache/GPL.

Verifiche effettivamente eseguite:

| Verifica | Esito | Limite |
|---|---|---|
| cargo test -p burstpeer-contracts --offline --target-dir target/a01 | PASS — 10 test | Contratti, non trasferimento reale |
| Hash v2 diverso dopo i primi 20 byte | PASS | Non prova il protocollo v2 |
| Gap eventi e cambio generazione | PASS | Non prova trasporto eventi esterno |
| Rate zero/blocco e assenza distinta da zero | PASS | Non prova effetto banda |
| File scelti completi vs seed integrale | PASS | Contatori sintetici validati |
| Oscuramento Debug delle sorgenti | PASS | Non prova tutti i log degli adattatori |
| Coordinate invalide/NaN e overflow revisione | PASS | Validazione locale |

La prima compilazione aveva rilevato un derive Eq mancante su Presence: corretto prima dell'esito riportato. La formattazione è stata applicata con cargo fmt. Cargo clippy del package con -D warnings è risultato PASS. La pipeline CI non è stata creata né eseguita; i test dell'intero workspace spettano al coordinatore.

Restano da verificare sugli adattatori reali: idempotenza concorrente e durevole, saturazione, cancellazione e terminal ack, recovery, wire codec/versionamento esterno, flussi torrent e prestazioni. Non è stato implementato un motore deterministico completo di fault injection in questa consegna: i test di valore non lo sostituiscono. A00 rimane BLOCKED. L'assenza di prove non è promossa a PASS.

File: [indice contratti](README.md), [lib.rs](../../crates/contracts/src/lib.rs), moduli identity/model/command/error/port e tests/contracts.rs. Nessun diagramma o GUI avviati.
