# A02 — adattatore metadati e confine motore

6 dicembre 2026. Sviluppo autorizzato esplicitamente dall'utente dopo la baseline di briefing 0.1 revisione 2. Il gate A00 rimane **BLOCKED**.

## Realizzato e verificato

`OfflineEngine` implementa `EnginePort` con un worker reale, coda comandi limitata per numero e byte, prenotazione preventiva degli slot per gli eventi terminali e finestra idempotente limitata. Legge realmente `.torrent`, valida v1/v2/hybrid attraverso `burstpeer-protocol-v2`, importa magnet senza fingere di risolverli, conserva snapshot coerenti e metadati immutabili, deduplica gli hash completi e mantiene TorrentId stabili tra sessioni. Stop e rimozione dalla lista modificano il catalogo; nessun payload viene cancellato.

Capacità di trasferimento, recheck, rate del traffico, discovery, peer live, I2P, SSL e tracker del backend risultano **Blocked**. Start/add con start=true non producono un falso successo. I contatori di traffico restano zero e i rate hanno assenza BackendBlocked. Nessun byte del payload è stato letto o scritto da questo adattatore.

I limiti configurabili sono `command_capacity`, `event_capacity`, `history_capacity`, `max_torrents`, `max_metadata_bytes` e `command_bytes_capacity`. Il budget metadati conta i byte codificati conservati; non viene presentato come misura o tetto della RSS. I request ID conservano impronte SHA256 dei contenuti, senza una seconda copia durevole di tutti i blob. La cronologia più vecchia terminale può scadere dopo `history_capacity`; le richieste pendenti non vengono espulse.

## Prove

8 test Rust effettivamente compilati ed eseguiti: fixture v1 A00 con infohash atteso, byte e rate onesti; ID e dedup tra sessioni; idempotenza/conflitto request ID; metadati invalidi; comandi bloccati; upgrade magnet con `.torrent`; backpressure affidabile prima dell'accettazione; revisione ottimistica e rimozione lista. **8 PASS**.

Compilazione diretta `rustc --edition 2024` della crate e delle sole dipendenze path `contracts` e `protocol-v2`, senza Cargo remoto e senza finestre. I test unitari del catalogo non sono prove di interoperabilità torrent.

## Blocchi riprodotti

`cargo info librqbit@9.1.0`: DNS `index.crates.io` non risolvibile. Lo spike registry offline non trova `anyhow`; quello git non dispone del checkout del commit fissato. Cache locale: nessun librqbit. Candidato conservato: `f23bacdddcc5318caa813418b8eb1b1d7307faaa`, non adottato o sostituito da questo adattatore.

TCP loopback IPv4/IPv6 fallisce 10013; UDP IPv4/IPv6 va in timeout 10060, nel probe std eseguito nuovamente. Nessun firewall, VPN, proxy o autorizzazione è stato cambiato; nessun tentativo di aggirare i vincoli. Nessuna interazione con lo schermo o il profilo qBittorrent personale.

Il prodotto torrent completo non è consegnabile come verificato sulla base di questi risultati. Servono ancora backend reale, patch richieste da A00, build riproducibili, test di trasferimento, recovery e benchmark.

## API d'integrazione

- Crate `burstpeer-engine`, dipendenze path `burstpeer-contracts`, `burstpeer-protocol-v2`.
- `OfflineEngine::new(EngineConfig::default()) -> Result<OfflineEngine>`.
- `EngineConfig { session_id, generation, command_capacity, event_capacity, history_capacity, max_torrents, max_metadata_bytes, command_bytes_capacity }`.
- `metadata(TorrentId) -> Result<Arc<Metainfo>>` per dettagli immutabili; magnet non risolto restituisce MetadataMissing.
- `EnginePort` per comandi, snapshot, eventi, operazioni e shutdown con join/timeout reale.

Base Git assente; ownership `crates/engine`, `crates/network`, `research/build-recovery`. Nessuna baseline documentale precedente alterata.
