# A13 — metadata e integrità V1/V2/hybrid

6 dicembre 2026. Baseline requisiti 0.1 revisione 2. Il nuovo incarico dell'utente autorizza lo sviluppo. Workspace condiviso `E:\burstpeer`; nessun commit Git base disponibile.

## Stato

**PASS per il componente metadata/integrità; BLOCKED per A13 completo e per la release.** Il codice compila ed esegue test reali offline. Non esiste qui un motore peer V2 e non è stata dimostrata interoperabilità di trasferimento con un'implementazione indipendente. I blocchi motore/rete A00/A02 restano distinti dai test del parser.

## Codice disponibile

- Crate `burstpeer-protocol-v2`, Rust originale, nessuna dipendenza esterna, nessun `unsafe`.
- Bencode canonico, intervalli originali, budget byte/nodi/profondità, rifiuto duplicati e interi non canonici.
- Lettura V1, V2, hybrid con SHA1/SHA256 dell'info dictionary originale e identità V2 completa.
- File tree, lunghezze e offset, padding hybrid, conteggio pezzi, confronto ordine/nomi/allineamento dei lati hybrid.
- Verifica piece layers con padding di digest zero; Merkle file/piece/proof e codec strutturale dei messaggi hash 21/22/23.
- Magnet btih esadecimale/base32, btmh SHA256 multihash, tracker, nome e candidati peer; conflitti tra hash della stessa versione rifiutati.
- Creazione canonica di torrent single-file nei tre formati, con flag private e tracker opzionali.
- Estrazione private, tiers tracker, webseed BEP19, certificato SSL dai metadati; ciò non implementa quei trasporti.

La verifica di layer condivisi avviene una sola volta per radice e il mapping hybrid è lineare: file duplicati non moltiplicano il costo SHA e non introducono ricerche quadratiche.

## API di integrazione

`parse_torrent(bytes)` usa i limiti predefiniti. `parse_metainfo(bytes, limits)` li rende espliciti. `TorrentMetadata` è alias di `Metainfo`. I campi pubblici contengono `name`, `format`, `info_hash_v1`, `info_hash_v2`, `piece_length`, `files`, `total_length`, `logical_length`, `pieces_v1`, `piece_layers`, `private`, `trackers`, `tracker_tiers`, `web_seeds`, `ssl_certificate`, `raw`, `info_range`.

`TorrentFile` contiene `path: Vec<String>`, `length`, `padding`, `pieces_root`, `offset`. `total_length` esclude padding; `logical_length` include padding/gap del relativo spazio di indirizzamento. Gli offset dei file vuoti non rappresentano byte trasferibili. Nei torrent hybrid sono conservati anche i file padding espliciti V1.

`parse_magnet(uri)` non apre connessioni. `Magnet::to_uri()` produce un URI canonico. I metadati restano immutabili; i path validati sono relativi e non autorizzano da soli un accesso al filesystem.

Limiti predefiniti: 32 MiB metadati, profondità bencode 64, un milione di nodi, centomila file, piece length fino a 64 MiB. V2 richiede una potenza di due almeno 16 KiB. Il parser interi è limitato a i128. Questi limiti sono modificabili passando `Limits`, salvo vincoli del protocollo.

## Prove eseguite

| Comando | Risultato |
|---|---|
| `python tests/protocol-v2/generate_fixtures.py` | PASS: fixture indipendenti e attesi con Python hashlib |
| `rustc --edition=2024 -D warnings --test crates/protocol-v2/src/lib.rs` con CARGO_MANIFEST_DIR impostato | PASS: 20 test |
| `cargo test --offline -p burstpeer-protocol-v2` | PASS: 20 test, zero errori |
| `cargo clippy --offline -p burstpeer-protocol-v2 --all-targets -- -D warnings` | PASS per il package |

La suite copre vettori hash noti e million-a, confini padding 55/56/63/64/65 byte verificati con hashlib, bencode ostile e budget, magnet, alberi e proof Merkle, layer corrotti, hybrid incoerente, file vuoti, versione futura, path Windows pericolosi, codec wire bounded e la fixture V1 A00 realmente letta con infohash atteso. Le fixture multifile V2/hybrid sono generate da un programma Python indipendente e includono padding e file vuoto; attesi in `tests/protocol-v2/fixtures/expected.json`. Output di una esecuzione in `test-output.txt`.

## Limiti e gate residui

- Nessun handshake, discovery, connessione o trasferimento V2/hybrid: **BLOCKED** dal backend/rete ancora non disponibile.
- Il codec hash valida la struttura e i limiti; correlazione alle richieste pendenti, lunghezza esatta della proof rispetto al file e verifica hash nel flusso sono responsabilità dell'integrazione engine.
- Verifica V1 e V2 simultanea dei payload hybrid durante download/resume: **NOT_RUN**, da integrare nel motore.
- Il controllo path è conservativo: rifiuta nomi non UTF8, nomi riservati, collisioni case, symlink e padding esplicito V2; non implementa un wizard di sanitizzazione. La risoluzione di junction/reparse point e le autorizzazioni della directory restano a storage.
- Creazione torrent solo single-file e input già bufferizzato; creation multi-file/streaming è lavoro residuo.
- SHA implementati per integrità del contenuto e metadati, senza accelerazione hardware o audit crittografico indipendente; non usarli per password, firma o autenticazione. Efficienza del motore non misurata da questi test.
- Nessun programma, GUI o finestra è stato aperto per l'attività A13.

## Provenienza e licenze

Implementazione applicativa originale Rust; non copiato o tradotto codice qBittorrent. Nessuna crate aggiunta e nessuna licenza open source assegnata al progetto proprietario. La reference Python è originale ed esclusivamente di test.

Specifiche primarie consultate: [BEP3](https://www.bittorrent.org/beps/bep_0003.html), [BEP9](https://www.bittorrent.org/beps/bep_0009.html), [BEP52](https://www.bittorrent.org/beps/bep_0052.html). Sono state usate per i requisiti del formato e dei messaggi, senza riusare implementazioni di client. La scelta del motore e il suo audit dipendenze restano aperti.

## File e integrazione

Ownership modificata: `crates/protocol-v2/`, `docs/protocol-v2/`, `tests/protocol-v2/`. Nessuna modifica vendor o profilo qBittorrent. Root coordina i membri del workspace. A02 è stato informato delle firme e usa questa crate per l'importazione offline. Nessuna proposta di cambiamento ai contratti condivisi.
