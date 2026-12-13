# flowpeer 0.1.0 Preview 7

## Nome e logo

Il programma ora si chiama **flowpeer**, in minuscolo: titolo, barra del programma,
dialoghi, informazioni prodotto, identificazione del client, eseguibile Windows,
CLI, collegamenti e installer. Gli eseguibili sono `flowpeer.exe` e
`flowpeer-cli.exe`. I nomi interni dei crate Rust e gli schemi del profilo non
vengono modificati, per mantenere la compatibilità con i dati esistenti.

Il logo allegato dall'utente è incorporato nell'applicazione, nell'icona Windows
e nell'installer. Il file originale è conservato in `assets/flowpeer-logo-source.png`.
Le copie per PNG/ICO mantengono disegno, colori e trasparenza; è stato eliminato
il solo margine trasparente esterno. L'ICO comprende 16, 24, 32, 48, 64, 128 e 256 pixel.
Provenienza e hash sono in `assets/FLOWPEER_LOGO.md`, incluso anche nell'installazione.

## Popup peer compatto

La finestra dettagli peer è inizialmente **360 × 420 punti**, con minimo 300 × 260.
È una finestra indipendente e rimane spostabile su tutto il desktop. Intestazioni,
icone e spaziature sono più compatti; in uno spazio stretto download e upload sono
disposti su due righe. Le informazioni e i file rimangono accessibili con lo
scorrimento. Le dimensioni di Aggiungi torrent restano 760 × 570 punti.

## Profili e aggiornamento

- Un profilo portable `flowpeer-profile` esistente ha la precedenza.
- In sua assenza viene riutilizzato il precedente `BurstPeer-profile` adiacente
  all'eseguibile. Il relativo contenuto non viene spostato o rinominato.
- Per l'installazione ordinaria si usa `%LOCALAPPDATA%/flowpeer/profile`, oppure
  il precedente `%LOCALAPPDATA%/BurstPeer/profile` se esiste e manca quello nuovo.
- L'installer mantiene l'identità di aggiornamento di BurstPeer. Su un'installazione
  esistente può mantenere la vecchia cartella del programma; sostituisce eseguibili,
  icone e collegamenti del prodotto, conservando profilo e download.
- Nuove installazioni usano la cartella programmi e i collegamenti flowpeer.

## Verifiche

Suite workspace: **201 PASS**, quattro casi esclusi dalla suite ordinaria.
Desktop: 37 PASS; launcher: 11 PASS. Coperti layout compatto nei due temi,
icona incorporata e precedenza/riuso dei profili nuovi e precedenti.

La finestra nativa peer è stata spostata tramite comandi di viewport oltre il
bordo della finestra principale, mantenendo le dimensioni compatte. Le immagini
dei moduli usano il framebuffer reale con dati sintetici. Per catturare il corpo
del popup viene utilizzato un viewport principale dedicato, dato che il backend
glow non gestisce Screenshot nei viewport immediati. I sorgenti temporaneamente
strumentati sono ripristinati prima della compilazione destinata alla consegna.

La consegna include le prove indipendenti di trasferimento e limiti di velocità
sul CLI esatto, discovery tramite tracker/magnet e verifica dell'installer.
Quest'ultima comprende l'aggiornamento dal setup BurstPeer Preview 6 in modalità
portable isolata, rimozione dei vecchi eseguibili, riuso automatico del vecchio
profilo, conservazione delle impostazioni, entrambe le lingue e disinstallazione
senza rimozione dei dati di prova.

Restano i limiti funzionali e di collaudo di [Preview 6](PREVIEW6_2026-12-10.md):
priorità dei singoli pezzi non supportata, attribuzione dei file al peer non
disponibile, geolocalizzazione approssimata, qualificazione BitTorrent V1 in
localhost. La build non è firmata. Il trascinamento manuale tramite automazione
Windows e l'integrazione dei collegamenti di un'installazione ordinaria non sono
ricollaudati dalla verifica portable.
