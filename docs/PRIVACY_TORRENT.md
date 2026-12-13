# BitTorrent e dati esposti durante una connessione

flowpeer rende visibili alcune informazioni delle connessioni del proprio client e aiuta a comprenderne il significato. Questa guida descrive il protocollo in generale: non tutte le estensioni citate sono implementate o mostrate nella preview.

## Uno swarm è una rete di partecipanti

Per ricevere e inviare pezzi di un torrent, un client deve trovare altri partecipanti e comunicare con loro. L'anonimato non è una proprietà del protocollo di base. Un osservatore può registrare ciò che vede dalla propria posizione nella rete; non ottiene automaticamente l'elenco completo di tutte le attività di un utente.

| Osservatore | Informazioni potenzialmente disponibili |
| --- | --- |
| Peer con cui si comunica | IP/porta osservati, info hash, peer ID, messaggi sui pezzi e traffico della connessione. |
| Tracker contattato | IP sorgente e dati dell'annuncio: info hash, porta, peer ID, contatori dichiarati e stato. |
| Nodi DHT coinvolti | Richieste relative a info hash e contatti annunciati o restituiti; nessun singolo nodo vede necessariamente tutto lo swarm. |
| Peer che ricevono PEX | Contatti IPv4/IPv6 di altri peer e possibili flag sulle connessioni. |

L'handshake associa la connessione a un info hash. Il peer ID è un identificatore del client, non un documento d'identità. I messaggi `bitfield` e `have` descrivono pezzi disponibili, senza dimostrare chi sia la persona che usa la connessione. [BEP 3 — specifica del protocollo](https://www.bittorrent.org/beps/bep_0003.html).

La DHT usa messaggi come `get_peers` e `announce_peer` per trovare o annunciare contatti associati a un info hash. La visibilità resta relativa ai nodi e alle richieste coinvolti. [BEP 5 — DHT](https://www.bittorrent.org/beps/bep_0005.html).

PEX può propagare i contatti dei peer ad altri partecipanti dello swarm, anche se non tutti si sono collegati direttamente tra loro. I messaggi possono includere preferenze di cifratura e indicazioni come seed/upload-only. Sono dati non attendibili per definizione e possono essere falsificati. [BEP 11 — Peer Exchange](https://www.bittorrent.org/beps/bep_0011.html).

## Client, metadati e inferenze

L'handshake esteso può dichiarare nome e versione del software, porta di ascolto, indirizzi IPv4/IPv6 e funzionalità supportate. Questi campi sono opzionali e dichiarati dal peer: non sono un'identificazione verificata. [BEP 10 — Extension Protocol](https://www.bittorrent.org/beps/bep_0010.html).

Un magnet non rende segreto il contenuto: lo scambio dei metadati permette di recuperare il dizionario `info` dagli altri peer. L'info hash può quindi essere associato ai nomi e alla struttura del torrent quando i metadati sono disponibili. Questo non rivela i percorsi locali di destinazione del computer remoto. [BEP 9 — scambio dei metadati](https://www.bittorrent.org/beps/bep_0009.html).

La velocità e i byte osservati riguardano il collegamento misurato e l'intervallo considerato. Non rappresentano la velocità totale della linea dell'altro partecipante, tutta la sua cronologia o la prova del completamento di un file.

## IP, paese e identità sono concetti diversi

Un IP osservato identifica un punto della comunicazione. Connessioni condivise, NAT e instradamenti intermedi impediscono di equipararlo automaticamente a una persona o a un dispositivo specifico.

flowpeer usa **DB-IP Country Lite** per stimare il paese con lookup locale. Il provider della preview non restituisce città o coordinate del peer; un punto sulla mappa può essere un riferimento grafico del paese. Il database Lite ha copertura e accuratezza ridotte. [DB-IP — dati e attribuzione](https://db-ip.com/db/lite.php).

Il lookup geografico non invia gli IP dei peer a un servizio GeoIP remoto. Lo script di aggiornamento scarica un intero database mensile. Questo riguarda il solo lookup: le normali comunicazioni torrent continuano a usare la rete.

## Cosa mostra oggi flowpeer

La preview espone endpoint IP/porta, software del client quando disponibile, byte scambiati e velocità campionate per connessione. La provenienza del peer resta sconosciuta se il motore non la comunica; alcuni flag e contatori rimangono assenti. La vista non attribuisce al singolo peer i file elencati nel torrent e non deduce dati mancanti.

Mascherare un IP nell'interfaccia protegge la sua visualizzazione, non modifica i pacchetti inviati alla controparte. La mappa serve a interpretare una stima, non a localizzare fisicamente gli utenti.

## Torrent privati e prove riproducibili

Un torrent privato limita la discovery ai peer forniti dal tracker autorizzato; non nasconde gli endpoint ai partecipanti con cui si comunica. La preview flowpeer non offre ancora il supporto completo ai torrent privati. [BEP 27 — Private Torrents](https://www.bittorrent.org/beps/bep_0027.html).

Per studiare questi fenomeni in modo riproducibile, la repository include un torrent sintetico e un peer indipendente limitato al loopback. Le prove locali illustrano lo scambio senza raccogliere elenchi di utenti da swarm pubblici. Non pubblicare screenshot, profili o tracce contenenti IP reali, identificatori personali o URL di tracker con credenziali.
