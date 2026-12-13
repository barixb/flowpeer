# flowpeer 0.1.0 Preview 8 — mappa, aggiunta torrent e velocità

## Box della mappa

Il box peer parte da **300 × 280 punti**, quello del client da **280 × 180**.
Un clic sull'icona apre o riposiziona il box a fianco del punto cliccato, usando
la posizione reale della finestra sullo schermo. Se manca spazio a destra, si
apre a sinistra; la posizione iniziale viene corretta anche vicino al bordo
inferiore e rispetta l'area di lavoro del monitor, esclusa la barra delle attività.
Il calcolo considera la scala DPI e le coordinate negative dei monitor secondari.

La finestra rimane indipendente e spostabile. La posizione viene ricalcolata a
un nuovo clic su un'icona, senza forzare continuamente la posizione scelta con
un trascinamento. IP, stato, velocità e quantità servita sono subito visibili;
i file selezionati sono raccolti in un elenco espandibile. Il mascheramento
dell'IP del client resta rispettato.

## Aggiungi torrent

La finestra mantiene **760 × 570 punti**, con minimo 520 × 380. Il modulo segue
il riferimento fornito: intestazioni con icone, campi allineati ai pulsanti,
destinazione in un riquadro, contenuti sempre incorniciati, messaggio vuoto
centrato, opzione di rimozione e pulsanti inferiori.

La sorgente accetta file o magnet nello stesso campo. Sfoglia è disponibile
anche dalla modalità magnet, ma la scelta file di Windows viene aperta solo
su richiesta. Anteprima, scelta dei file, destinazione e conferma prima del
trasferimento mantengono i controlli precedenti. Il pulsante di avvio resta
disabilitato finché manca una selezione valida.

## Velocità

- Riquadro con intestazione e legenda dei valori correnti, download ciano e
  upload ambra, con scala verticale in MiB/s e griglia orizzontale.
- Ultimi **60 secondi**, riferiti all'ultimo campione, con tacche fino ad Adesso.
  La scala verticale si adatta ai dati misurati.
- Il passaggio del mouse mostra la linea di riferimento e le due velocità del
  campione vicino. Nella parte di finestra temporale senza campioni non viene
  esteso il valore più vecchio.
- Le misure assenti interrompono la curva; non sono convertite in zero. Il
  grafico non crea campioni aggiuntivi o smoothing dei dati del motore.
- Stesso impianto nei temi chiaro e scuro, con etichette italiane o inglesi.

## Verifiche

Workspace: **206 test PASS**, quattro esclusi dalla suite ordinaria. Desktop:
42 PASS; launcher: 11 PASS. Coperti clic reali simulati sulle icone disegnate
di peer e client, posizionamento ai bordi e su coordinate negative, espansione
dei file, limiti del modulo, visibilità del comando inferiore alla dimensione
predefinita, assi e finestra temporale del grafico, lettura al cursore e assenze.

Le finestre native peer e client sono state aperte attraverso lo stesso percorso
di posizionamento e la loro posizione effettiva è stata confrontata con quella
calcolata, entro l'arrotondamento dei pixel. Evidenze in
`research/flowpeer-preview8-2026-12-10/*-native-*.json`.

Le immagini sono framebuffer reali dei moduli, con dati sintetici per il solo
collaudo visivo. Per catturare i corpi dei dialoghi vengono renderizzati in un
viewport principale dedicato, dato che glow non gestisce Screenshot nei viewport
immediati. Gli strumenti di cattura sono rimossi dai sorgenti prima della build
consegnata. I grafici delle anteprime non rappresentano traffico dell'utente.

Il CLI consegnato è **identico byte per byte** a quello qualificato in Preview 7:
sono riutilizzate, tramite verifica SHA-256, le otto prove indipendenti di
trasferimento/limiti e le due di tracker/magnet. Non sono dichiarate nuove
esecuzioni di quelle prove per questa modifica esclusivamente desktop.

L'installer viene verificato in un ambiente portable isolato, con aggiornamento
da BurstPeer Preview 6, conservazione del profilo, entrambe le lingue e
disinstallazione che conserva i dati di prova. Restano non ricollaudati il
trascinamento manuale tramite automazione Windows, tutte le combinazioni di
monitor/DPI e l'integrazione dei collegamenti di un'installazione ordinaria.

Restano i limiti funzionali precedenti: priorità dei singoli pezzi non supportata,
file del torrent non attribuibili al singolo peer, geolocalizzazione approssimata,
contabilità della quota servita relativa alle connessioni attive. Trasferimenti
qualificati BitTorrent V1 in localhost; V2/hybrid, privati/SSL, I2P, tracker
integrato e ricerca plugin non completati. La build non è firmata.
