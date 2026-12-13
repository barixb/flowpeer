# ADR A00 — motore torrent Rust

Data: 6 dicembre 2026. Baseline BurstPeer 0.1, revisione requisiti 2. Stato: **proposta motivata, adozione bloccata dal gate A00**. Commit base BurstPeer: assente; E:\burstpeer non è un repository Git. Ownership: A00.

## Decisione proposta

Mantenere librqbit come candidata e fissare per la prossima qualificazione un fork Rust del commit upstream **f23bacdddcc5318caa813418b8eb1b1d7307faaa**. Confrontare separatamente la crate pubblicata **=9.1.0** e il suo tag upstream **4309d38769ef93f6ee4f01a1ab147009a197fa8f**. Usare inizialmente `default-features=false`, `rust-tls`; fissare il lock solo dopo risoluzione e verifica delle fonti. La candidata non è un motore definitivamente scelto e non autorizza A01.

Il tag v9.1.0 e main condividono il numero di versione ma differiscono di cinque commit: metriche peers.seen, collisioni ID in aggiunte concorrenti, fake-peer harness wire, annunci HAVE e registrazioni LSD multiple. Main evita di iniziare da bug già corretti upstream, ma nessuna di queste correzioni è stata collaudata su questa macchina.

## Contesto ed evidenze

- Rust è disponibile: rustc/cargo 1.100.0. Il probe std GNU compila e gira. MSVC non trova link.exe; gnullvm non trova il linker previsto.
- TCP loopback IPv4/IPv6 fallisce con 10013 sia in Rust sia in Python; UDP loopback non riceve e va in timeout. Cargo non risolve index.crates.io; il checkout git non è disponibile offline. Non sono stati aggirati i vincoli dell'ambiente.
- Il registro ufficiale conferma librqbit 9.1.0 non yanked e checksum archivio. Dipendenze/feature del manifest corrispondono al tag; archivio e `.cargo_vcs_info.json` non acquisiti, quindi equivalenza dei sorgenti non provata.
- Il codice fornisce v1, magnet, stop/start, storage e resume, TCP/uTP, discovery e statistiche. Nessun trasferimento reale del motore è stato eseguito da A00.
- Il requisito BurstPeer di picker esteso, budget per peer, slot upload e code bounded non è soddisfatto dalle API pubbliche esaminate. I siti di modifica sono localizzati; estendibilità non significa patch implementata o verificata.
- Il codice Windows `BindDevice` della dipendenza 0.7.0 ispezionata restituisce NotSupported; il client HTTP esclude il binding per Windows. Il comportamento fail-closed completo richiede implementazione e cattura di rete.
- Il motore è dichiarato Apache-2.0; Rust-TLS abilita anche AWS-LC C/assembly. Questo è supporto crittografico da inventariare e motivare, non un motore C++ nascosto. Il grafo distributivo e l'audit transitive non sono chiusi.

Report completo: [A00_REPORT](../../research/backend-qualification/A00_REPORT.md), [capability](../../research/backend-qualification/CAPABILITIES.md), [risorse](../../research/backend-qualification/RESOURCES.md), [licenze](../../research/backend-qualification/DEPENDENCIES_LICENSES.md), [test](../../research/backend-qualification/test-results.csv).

## Conseguenze tecniche

Occorre un fork mantenuto con patch piccole e proprietario unico del vendor, senza esporre strutture interne a GUI/API. Le prime patch dovranno fornire: picker revisionato, budget gerarchici con riserve/rimborsi, upload slot e Cancel, code limitate, endpoint/trasporti iniettabili, snapshot coerenti con connection ID e shutdown con drain/join. Il registro completo delle risorse e i benchmark accompagnano ogni hook.

V2/hybrid, I2P, torrent SSL, tracker integrato, MSE/PE, webseed e super-seeding restano nello scope finale. V2 incide subito su identità e mapping file/pezzo: non congelare contratti soltanto Id20. Il parser magnet btmh e l'accettazione del lato v1 di un hybrid non dimostrano supporto v2. La mappa consuma snapshot fuori dai lock del motore. I plugin Python sono opzionali ed esterni al core; nessun ulteriore catalogo provider Rust viene imposto.

## Alternative considerate

1. **Crate 9.1.0 senza patch**: non idonea a congelare l'architettura per i gap dei controlli e le correzioni successive già note.
2. **Fork Rust dal main fissato**: candidata preferita per rivalutazione, con gate ancora chiuso. Consente mantenere primitive già presenti e aggiungere i controlli sotto un confine applicativo.
3. **Revisione del motore restando Rust**: necessaria se patch, correttezza o costi non risultano sostenibili dopo prove reali. Nessun altro motore completo è già qualificato da A00. Per moduli: SAM Rust/yosemite da qualificare, tracker Rust originale Windows con eventuali codec aquatic; server aquatic completo non supporta la prima piattaforma secondo il README.

Libtorrent C++ via FFI non è un'alternativa consentita. Ridurre lo scope non è una soluzione adottata da questo ADR.

## Condizioni per accettare o respingere

**Accettare** solo dopo: build riproducibili Windows dei due candidati, TC01/03/04/13 con hash esterni, upload/download e due implementazioni indipendenti, primitive picker/budget peer/slot/queue dimostrate sul wire, privati corretti, binding/proxy/DNS/no-fallback verificati, cancellazione e backpressure, grafo feature e licenze chiuso, CPU/MiB e memoria/I/O misurati. Le prove prolungate e dei moduli finali seguiranno i rispettivi gate senza dichiararne il supporto in anticipo.

**Respingere/rivedere** la scelta se manca una primitiva essenziale mantenibile, se integrità o vincolo rete falliscono dopo le patch, se il costo misurato viola gli obiettivi concordati o se una dipendenza essenziale non è distribuibile nel prodotto proprietario e non sostituibile entro il confine Rust.

Esito attuale: **BLOCKED, non superato**. Sei controlli statici contro requisiti risultano FAIL e sono distinti dai blocchi ambientali. L'ambiente impedisce la dimostrazione runtime; non è una prova che librqbit fallisca un trasferimento. Riferimenti e comandi di riproduzione sono nella cartella A00. Nessuna baseline condivisa è stata modificata e nessun incarico successivo avviato.
