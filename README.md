# flowpeer

Client BitTorrent desktop in Rust per Windows, nato come **BurstPeer**, con una vista sulle connessioni e sui dati che vengono condivisi durante un trasferimento.

## Obiettivo

flowpeer vuole rendere comprensibile ciò che succede quando si partecipa a uno swarm: con quali peer si comunica, quali informazioni sono disponibili e quanta parte del trasferimento passa attraverso ogni connessione. Affianca alla gestione dei torrent una mappa, un elenco dei peer e statistiche misurate dal motore.

La repository documenta anche il lato privacy del protocollo: **usare BitTorrent non rende anonimi**. I dati necessari a trovare gli altri partecipanti e scambiare i pezzi possono rendere osservabile la propria presenza nello swarm. La [guida ai dati esposti](docs/PRIVACY_TORRENT.md) distingue ciò che il protocollo comunica, ciò che si può stimare e ciò che flowpeer mostra effettivamente.

## Quali dati può esporre BitTorrent

La disponibilità dipende dal client, dalle estensioni, dalla configurazione e dal punto di osservazione.

| Dato | Come può emergere |
| --- | --- |
| IP e porta della connessione | Sono visibili alla controparte; tracker e sistemi di discovery distribuiscono contatti dei peer. |
| Associazione a un torrent | L'info hash identifica lo swarm nelle comunicazioni del protocollo. |
| Identificatore e software del client | L'handshake comunica un peer ID; alcune estensioni possono aggiungere nome e versione. |
| Disponibilità dei pezzi e attività | I messaggi di scambio e i dati ricevuti permettono osservazioni sulla singola connessione. |
| Paese stimato | Si può ricavare dall'IP con un database geografico; non è una posizione GPS né l'identità di una persona. |

Riferimenti: [protocollo BitTorrent](https://www.bittorrent.org/beps/bep_0003.html), [DHT](https://www.bittorrent.org/beps/bep_0005.html), [handshake esteso](https://www.bittorrent.org/beps/bep_0010.html), [PEX](https://www.bittorrent.org/beps/bep_0011.html). Approfondimenti ed esempi nella [guida privacy](docs/PRIVACY_TORRENT.md).

## Stato della preview

La revisione documentata più recente è **0.1.0 Preview 8.1**, per Windows x64. È un progetto in sviluppo; i moduli presenti nel workspace non equivalgono a funzionalità complete del prodotto.

- Trasferimenti BitTorrent V1 pubblici, importazione di file `.torrent` e magnet, avvio/arresto, recheck e selezione dei file.
- Interfaccia desktop e CLI che utilizzano gli stessi servizi applicativi.
- Elenco peer con IP/porta, client quando disponibile, velocità e byte scambiati sulla connessione.
- Mappa con stima del paese tramite database locale, bandiere e dettagli dei peer.
- Grafico delle velocità, temi chiaro/scuro, italiano/inglese e disposizione persistente.

I trasferimenti V2/hybrid, i torrent privati/SSL, I2P, il tracker integrato e la ricerca tramite plugin restano incompleti. Il parser di metadati V2/hybrid non implica il supporto dei relativi trasferimenti. La geolocalizzazione non determina città o coordinate reali del peer; i file del torrent non sono attribuibili al singolo peer dalla vista attuale. I valori che il motore non fornisce restano indicati come assenti.

Dettagli: [Preview 8.1](docs/FLOWPEER_PREVIEW8_1.md), [Preview 8](docs/FLOWPEER_PREVIEW8_2026-12-10.md) e [README storico](README_PREVIEW_ARCHIVE.md). I rapporti storici possono citare build, immagini e log conservati solo nel workspace locale.

## Struttura

| Percorso | Responsabilità |
| --- | --- |
| `crates/launcher`, `crates/desktop` | Avvio e interfaccia desktop |
| `crates/application`, `crates/contracts` | Servizi condivisi, comandi e modelli |
| `crates/engine`, `crates/network` | Integrazione del motore e componenti di rete |
| `crates/storage`, `crates/policy` | Persistenza e regole applicative |
| `crates/geolocation`, `assets/geo` | Lookup geografico locale e attribuzioni |
| `crates/cli`, `crates/api` | CLI e API locale |
| `tests`, `research/backend-qualification` | Test e fixture sintetiche per prove su loopback |

La prima integrazione del motore usa **librqbit 9.1.0**. I crate conservano il prefisso storico `burstpeer-`.

## Compilare su Windows

Servono Rust/Cargo, il target `x86_64-pc-windows-gnullvm` e una distribuzione completa **LLVM-MinGW UCRT x64** dalle [release ufficiali](https://github.com/mstorsjo/llvm-mingw/releases). Python 3 serve per i test e gli strumenti di packaging. La toolchain C, i binari compilati e gli installer non sono inclusi nella repository.

Da PowerShell, nella cartella del progetto:

```powershell
rustup target add x86_64-pc-windows-gnullvm
cargo fetch --locked

# Sostituire il percorso con quello della propria toolchain LLVM-MinGW.
.\scripts\build-windows.ps1 -Release `
  -ToolchainDirectory 'C:\DevTools\llvm-mingw-20261202-ucrt-x86_64' `
  -TargetDirectory target/public-build
```

`cargo fetch` prepara le dipendenze perché il builder lavora con `--offline --locked`. Gli eseguibili sono `flowpeer.exe` e `flowpeer-cli.exe` in `target/public-build/x86_64-pc-windows-gnullvm/release/`. La build non avvia il desktop.

```powershell
.\target\public-build\x86_64-pc-windows-gnullvm\release\flowpeer-cli.exe --help
.\target\public-build\x86_64-pc-windows-gnullvm\release\flowpeer.exe
```

Per il packaging Windows consultare [gli strumenti e le istruzioni](packaging/windows/README.md).

## Verifiche

La suite di accettazione usa un torrent sintetico di 8 MiB e un peer Python indipendente su localhost. Non richiede torrent di terzi. Dopo aver compilato la CLI:

```powershell
python .\tests\acceptance-v1\run_acceptance.py `
  --binary .\target\public-build\x86_64-pc-windows-gnullvm\release\flowpeer-cli.exe `
  --output .\target\acceptance-publication
```

La directory di output deve essere nuova. Le prove distinguono PASS, FAIL e BLOCKED e verificano trasferimenti, ripresa e limiti di velocità. Questi risultati non sostituiscono prove su reti pubbliche o un collaudo visivo. Vedere [metodo e limiti](research/v1-acceptance/README.md).

## Dati e licenze

Questa pubblicazione include sorgenti, documentazione e fixture sintetiche. Profili personali, stato delle sessioni, tracce, log di esecuzione, cache, toolchain e pacchetti di distribuzione locali sono esclusi da Git.

Il codice applicativo mantiene lo stato proprietario indicato nella documentazione originale; questa pubblicazione non introduce una licenza open source. Le dipendenze e i dati di terzi mantengono le proprie licenze. Attribuzioni incluse:

- [IP Geolocation by DB-IP](https://db-ip.com/), Country Lite, [CC BY 4.0](assets/geo/dbip-country-lite.LICENSE.txt).
- [Natural Earth](crates/desktop/assets/NATURAL_EARTH.md), per lo sfondo cartografico.
- [Bandiere](crates/desktop/assets/FLAGS.md) e [logo flowpeer](assets/FLOWPEER_LOGO.md).

Usare contenuti che si è autorizzati a condividere. Per esperimenti sulla privacy, preferire fixture e sessioni proprie ed evitare di pubblicare dati identificabili di altri partecipanti.
