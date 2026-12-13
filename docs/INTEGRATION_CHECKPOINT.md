# BurstPeer — checkpoint di sviluppo del 6 dicembre 2026

**Esito prodotto: BLOCKED. Il programma finale non è pronto.** Il codice applicativo sviluppato resta privato; nessun client finito o motore torrent qualificato è dichiarato da questa consegna.

La richiesta dell'utente di avviare tutti gli agenti necessari ha autorizzato lo sviluppo oltre la precedente fase di briefing. Sono stati avviati sei agenti su contratti/osservabilità, motore/rete, storage, policy/estensioni, desktop e protocollo. Alcune attività sono state interrotte dal limite di utilizzo del servizio. Il coordinatore ha ripreso l'integrazione dai file salvati, senza aprire finestre o usare mouse/tastiera.

## Risultati verificati sul codice corrente

| Verifica | Esito | Portata |
| --- | --- | --- |
| Test workspace senza desktop nativo/launcher | PASS: **135 test**, 2 fixture Python ignorate in questa esecuzione | Codice reale, I/O locale e thread; nessun trasferimento torrent |
| Modello desktop senza feature native | PASS: **7 test** | Mappa, conteggi, 10.000 connessioni sintetiche, rate assenti, errore worker; nessuna finestra |
| Clippy dell'intero workspace e di tutti i target, `-D warnings` | PASS | Include codice desktop e launcher; non ne prova l'avvio |
| Compilazione CLI e smoke test | PASS | Doctor, ispezione fixture V1, importazione ferma, lettura dopo nuovo processo, salvataggio impostazione/profilo |
| Test harness desktop nativo | FAIL all'avvio: **0xC0000005**, prima di `--list` | L'origine rimane aperta; non attribuita automaticamente all'UI o all'ambiente |
| librqbit candidato e trasferimenti reali | BLOCKED | Dipendenze assenti, DNS Cargo non risolvibile, socket Windows non disponibili |
| Rilascio finale, installer, interoperabilità e benchmark | NOT_RUN / BLOCKED | Non sostituiti dai test dei moduli |

I 142 test superati comprendono due gruppi distinti (135 core e 7 modello desktop). Il comando che include i test desktop nativi **non passa**; non viene presentato come un workspace interamente collaudato. Le due fixture Python opzionali sono state eseguite con successo dall'agente A11 in precedenza, ma restano ignorate nel conteggio integrato riportato qui.

Log: [core](test-integration-output.txt), [modello desktop](test-desktop-model-output.txt), [Clippy](clippy-integration-output.txt). La GUI vera non è stata aperta, in conformità al vincolo dell'utente.

## Integrazione realizzata

- Application comune per catalogo, impostazioni, profili, CLI e API opzionale. Importazione `.torrent` realmente validata; magnet registrato senza fingere il recupero dei metadati. Start del trasferimento restituisce un errore di capability.
- Archivio durevole e ripristino degli ID interni. Corrette le regressioni import duplicato `.torrent`→magnet, preflight dei record troppo grandi e distinzione del conflitto di revisione. Aggiunto un test magnet V2→metadati hybrid→riavvio mantenendo l'ID originale.
- Snapshot GUI adattato agli stessi servizi. Dettagli solo per torrent selezionato e vista aperta, con limite di righe esplicito; metadati condivisi mediante Arc senza ricalcolo hash a ogni refresh.
- Campionamento aggregato su thread separata anche senza viste aperte, sottoscrizioni con scadenza, trace locali con durata/spazio e chiusura sincronizzata. Lookup geografico asincrono locale quando la vista mappa è attiva, con generazione/connessione e qualità/assenze preservate. Nessun dataset IP o mappa geografica di terzi incorporato.
- Confinamento API locale opzionale, autenticazione e parser HTTP limitato; i test codec non dimostrano che il listener funzioni. La compatibilità qBittorrent è soltanto il piccolo sottoinsieme documentato.
- Tutti i moduli originali sono membri del workspace; Cargo.lock centralizzato. I moduli policy, scheduler, transfer-control, automazioni, Python e tracker hanno primitive reali, ma il loro collegamento al prodotto non è completo.

## Blocchi e prossime attività obbligatorie

1. Acquisire sorgenti/dipendenze del motore tramite un ambiente autorizzato con rete funzionante, compilare la candidata fissata e riaprire A00. Non viene aggirata la sandbox né cambiato firewall/VPN/proxy.
2. Innestare e misurare controlli picker/budget/slot/code, cancellazione e shutdown; completare rete Windows/private/proxy e tutte le funzioni protocollari concordate. L'adattatore offline non sostituisce il motore Rust esistente richiesto.
3. Diagnosticare il crash del test harness desktop con una toolchain Windows completa e prove native. È disponibile un helper LLVM originale per import-library, ma la riuscita del link non ne certifica il comportamento runtime. I probe COM/Win32 minimi passano; la causa specifica del crash resta non stabilita.
4. Completare automazioni/plugin/tracker, mappe e dati geografici, API e controlli nell'interfaccia; verificare UTF-8, DPI, accessibilità, sicurezza e tutti i casi TC del dossier. Le capability non implementate devono continuare a essere esplicite.
5. Misurare prestazioni e affidabilità del motore, eseguire prove prolungate, qualificare installazione/aggiornamento e chiudere EULA, provenienza, asset e audit licenze prima della distribuzione.

L'inventario [dipendenze Windows](dependencies-windows.txt) riporta le dichiarazioni Cargo del grafo locale del launcher, incluse dipendenze di build. Non è un audit legale, un inventario degli asset/font o uno SBOM distributivo completo. Nessun codice GPL di qBittorrent è stato copiato o tradotto nel nuovo programma.

I sorgenti e le fixture vengono conservati in un archivio di checkpoint per la ripresa. Non contiene un eseguibile desktop pronto all'uso. Non è stata modificata la configurazione qBittorrent personale e non è stata pubblicata alcuna parte del progetto.
