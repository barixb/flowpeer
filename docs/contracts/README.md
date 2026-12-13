# Contratti Rust — schema 1

6 dicembre 2026. La nuova istruzione dell'utente autorizza lo sviluppo completo e sostituisce il precedente confine di sola analisi. I contratti originali della baseline 0.1 revisione requisiti 2 sono ora rappresentati nella crate `burstpeer-contracts`, senza dipendenze esterne e senza dipendenze da GUI, archivio o motore. L'adozione del motore resta subordinata alle prove A00: questa fondazione non costituisce un PASS del gate.

## Identità e unità

Gli ID applicativi sono newtype distinti su u128, stampati come 32 cifre esadecimali. Non sono IP, percorsi o informazioni personali. Chi genera gli ID deve garantirne unicità nel relativo archivio. I contatori e i rate sono u64, byte e byte/s. `UtcMillis` rappresenta millisecondi Unix UTC; le durate usano `Duration` e le misure locali devono usare `Instant`.

`TorrentHashes` distingue V1, V2 e Hybrid e conserva SHA256 completo a 32 byte. L'alias v1 di un hybrid può deduplicare un ingresso v1, ma un'identità troncata per il protocollo non sostituisce mai la chiave v2. Gli indici file e pezzo portano anche torrent e revisione metadati.

`Presence<T>` distingue un valore da un'assenza motivata. Zero misurato e valore indisponibile non sono equivalenti. `RateLimit::Blocked` blocca il payload; `Unlimited` rimuove soltanto quel tetto. I limiti finiti richiedono rate e burst positivi. `EffectiveRate` conserva valore richiesto, effettivo, revisione e motivazioni.

## Porte

`EnginePort` è Send + Sync e offre submit, snapshot, poll_events, operation e shutdown. Submit deve essere rapido e accettare soltanto in una coda limitata. Un receipt Accepted non prova l'applicazione: un successivo OperationChanged terminale la conferma. La stessa request con contenuto diverso è un conflitto da applicare nell'implementazione della porta; il contratto non conserva un journal globale.

PayloadStorage separa lettura/scrittura autorizzata, flush e root. QuotaStore richiede prenotazione durevole prima del payload e rimborso esplicito; i fondi non riconciliati restano spesi dopo crash. GeoProvider descrive il lookup neutrale. Un worker geografico può trasformare questa porta in lavoro asincrono fuori dai lock del trasferimento.

## Snapshot, eventi e dati geografici

SessionSnapshot contiene sessione, generazione, revisione e sequenza. PeerSnapshot usa ConnectionId e generazione; riconnettersi non dimostra l'identità di un peer precedente. EventCursor rifiuta schema diverso, generazione diversa, eventi mancanti e fuori ordine; non applica delta incoerenti. Il frontend deve riacquisire lo snapshot.

La completezza dei file scelti è distinta dal seed completo. TorrentSnapshot valida i vincoli sui contatori. Le coordinate geografiche finite e nei limiti possono essere validate; livello geografico e raggio restano opzionali. La posizione è una stima dell'IP, non della persona.

## Serializzazione

Questa crate non introduce serde e non dichiara un codec JSON implicito. Gli adattatori CLI/API devono versionare esplicitamente gli envelope con `SCHEMA_VERSION = 1`, stampare ID come stringhe esadecimali, hash come stringhe esadecimali di lunghezza fissa e non convertire u128 o contatori grandi in float JSON. Le assenze devono includere un motivo. La serializzazione effettiva è responsabilità dell'adattatore API e deve essere collaudata sul wire prima di dichiarare la compatibilità esterna.

Le sorgenti torrent hanno un Debug oscurato per non esporre path, magnet, credenziali o metadati. I messaggi AppError devono essere costruiti già oscurati; la conversione automatica da io::Error evita di salvare il testo OS potenzialmente sensibile.

## Toolchain e integrazione

Il toolchain locale installato è stable GNU Windows, rustc/cargo 1.100.0. rust-toolchain.toml seleziona l'alias già installato e non modifica il toolchain globale. L'alias stable non è una garanzia di riproducibilità futura; la pipeline di rilascio deve fissare toolchain, linker e lock verificati senza dichiarare chiuso il gate A00. Cargo.toml non attribuisce una licenza OSS al codice applicativo.

Il coordinatore possiede nuovamente Cargo.toml root dopo questo handoff e integra i membri degli altri agenti. Non sono state modificate baseline, configurazione qBittorrent o finestre del computer.

Vedi [report di implementazione](IMPLEMENTATION_REPORT.md) e [contratti di origine](../../deliverables/BurstPeer_v0.1/Contratti.md).

