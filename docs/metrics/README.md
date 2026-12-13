# Telemetria e geolocalizzazione locale

Queste due crate stdlib-only implementano raccolta locale e GeoIP senza usare finestre, mouse o tastiera. Nessuna richiesta HTTP, DNS o invio di IP esterno è eseguito. I valori descrivono gli snapshot forniti dal motore/applicazione; nessun peer o trasferimento è simulato nel prodotto.

## Lookup geografico

`burstpeer-geolocation` offre CsvGeoProvider, MissingGeoProvider, CachingGeoProvider e AsyncGeoWorker. In assenza del dataset il lookup risponde DatasetMissing. I dati dei test sono dichiaratamente sintetici e non sono una mappa IP reale. Nessun dataset o cartografia di terzi è stato incorporato; l'importazione di un dataset richiederà verifica delle sue condizioni d'uso.

Il CSV utente UTF-8 è orientato a righe, con questa intestazione esatta:

```text
cidr,country_code,region,city,latitude,longitude,level,accuracy_radius_km
```

I campi geografici possono essere vuoti. Latitude e longitude vanno forniti insieme e devono essere finiti e nei rispettivi intervalli. Level ammette country, region, city, network oppure vuoto. Il raggio è un numero intero facoltativo di chilometri e non viene inventato. Il paese ha un codice maiuscolo di due lettere; il parser verifica il formato e non certifica l'assegnazione ISO. Le virgolette CSV possono racchiudere virgole e doppie virgolette escapate. Non sono ammessi newline nei campi o caratteri di controllo. Una riga ha massimo 16 KiB e il numero di record è configurato dal chiamante. I CIDR sono normalizzati; duplicati normalizzati sono rifiutati e vince il prefisso più specifico.

Le coordinate rappresentano la stima contenuta nel dataset. Un record country con coordinate assenti resta senza punto geografico: non viene trasformato in una città o un centroide. La posizione di VPN/proxy può riguardare l'intermediario. Il lookup non identifica persone.

IPv4, IPv6 e IPv4 mapped sono gestiti. Le reti private, locali, multicast, documentali e altri intervalli speciali noti restituiscono un'assenza. La classificazione conservativa del modulo non è un censimento completo aggiornato del registro IANA e non prova raggiungibilità. Un endpoint I2P risponde NonIpEndpoint.

La cache LRU conserva risultati positivi e negativi entro il numero configurato di voci. Il provider è immutabile: per cambiare dataset/revisione bisogna creare provider e cache nuovi. Gli indirizzi mapped vengono normalizzati dal lookup CSV; chi usa cache e provider diversi deve mantenere la stessa normalizzazione.

Il worker ha una sola thread e code request/reply limitate. try_request non attende spazio in coda: restituisce ResourceLimit. Le risposte in eccesso sono scartate con contatore dropped_replies; il consumer può richiedere nuovamente dati scaduti. Shutdown chiude la coda e fa join. Un GeoProvider di terzi che blocca indefinitamente può impedire il join: il contratto richiede provider locale finito e non implementa kill della thread.

GeoRequest conserva sessione, generazione, revisione, connessione, torrent ed endpoint. apply_geo_replies rimuove prima peer disconnessi e rifiuta generazioni diverse, risposte future ed endpoint non corrispondenti. L'indice per ConnectionId evita una scansione quadratica per l'intero batch. Il chiamante deve usare ConnectionId nuovo per ogni connessione e aggiornare session_generation coerentemente.

## Telemetria e viste

`burstpeer-observability` offre TelemetryHub. Capture conserva aggregati anche con zero viste aperte. Aggregate_capacity limita lo storico. Le viste aprono lease per Scope con durata positiva, rinnovo e chiusura. Scaduta la lease, i dettagli non sono più raccolti; gli aggregati continuano. Detail_capacity, max_leases e max_metrics_per_snapshot limitano memoria e lavoro. Il numero di campioni dettagliati rimossi dal buffer è esplicito.

Snapshot_samples estrae solo i dati della scope richiesta e non enumera tutti i pezzi o tutti i peer per ogni refresh aggregato. I contatori arrivano dallo snapshot; i rate assenti mantengono il motivo. I campioni aggiuntivi mantengono unità, qualità e fonte. Non sono introdotti valori CPU/RAM di fantasia: system_resource_samples legge soltanto available_parallelism tramite std e segnala CPU time e working set come Unsupported finché non viene collegato un collector di piattaforma.

ResourceRegistry ammette descrittori estendibili, con proprietario, metriche, capability di controllo, unità, range e costo. Rifiuta duplicati, range invertiti e campi non limitati. Un descrittore registrato non promuove automaticamente la capability a disponibile.

## Registrazioni temporanee

TraceManager registra TSV locali per Scope. Start prende TraceRequest con durata monotona, limite byte e filtro metriche. Il limite totale considera tutti i file regolari già presenti nella directory e tutti i trace gestiti. Il manager scrive una riga solo se rientra sia nel budget del trace sia in quello globale; i record si arrestano con motivo esplicito. Stop chiude, flush e sync_all; stop_all va chiamato alla chiusura dell'applicazione.

La retention elimina soltanto i file esatti creati e tuttora posseduti da questo manager dopo il termine del trace. I file precedenti o sconosciuti sono conteggiati ma non eliminati automaticamente. Questo evita cancellazioni arbitrarie e può esaurire il budget dopo riavvii: serve una futura gestione dell'inventario durevole dei trace per applicare retention tra processi. Non è stato dichiarato risolto questo limite.

I valori liberi di tipo Text sono oscurati; nomi e fonti ammettono soltanto token limitati. URL, password, cookie e passkey non sono salvati come testo arbitrario dei campioni. Gli ID di scope restano tecnici. I file non includono il payload torrent.

La directory deve appartenere al programma e deve essere già autorizzata dalle regole di storage. La verifica locale rifiuta symlink della directory finale/file, ma non costituisce da sola una garanzia contro tutte le junction/reparse point o una race tra processi; l'autorizzazione robusta del root è responsabilità del livello storage/piattaforma. Non sono stati modificati ACL o firewall.

## Integrazione

Il coordinatore deve aggiungere crates/geolocation e crates/observability ai members del workspace e collegare capture al servizio applicativo. Per la GUI/API si espongono solo query e comandi applicativi; nessun accesso al DB o ai lock interni del motore. I moduli compilano e sono testati separatamente, ma la consegna non dichiara già effettuato il collegamento in desktop, API, mappa o tracker.

Prove e limiti: [report A07](IMPLEMENTATION_REPORT.md). Le firme effettive sono nei moduli Rust e i test si trovano sotto crates/geolocation/tests e crates/observability/tests.

