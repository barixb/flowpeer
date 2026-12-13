# Flowpeer 0.1.0 Preview 8.1 per Windows x64

Questa revisione usa il profilo Cargo release. Il setup include il client desktop, la CLI, il database geografico, le attribuzioni e il programma di disinstallazione. L'utente può avviare il client senza installare gli strumenti di sviluppo.

Il primo avvio in modalità portable conserva il profilo accanto all'eseguibile. L'aggiornamento riconosce anche la cartella preesistente `BurstPeer-profile`. In una normale installazione per utente il profilo nuovo si trova in `%LOCALAPPDATA%\flowpeer\profile`.

Le tecnologie assistive ricevono le etichette di apertura e chiusura delle cartelle e dell'elenco peer nella lingua selezionata. Il manifest riporta gli hash dei file inclusi. Il file `qualification.json` contiene le misure di trasferimento della CLI di questa revisione, ottenute con peer indipendenti in rete locale simulata.

Il launcher, la CLI e l'API indicano la stessa versione del setup. La CLI accetta le opzioni globali `--profile` e `--isolated` in entrambi gli ordini. Se un magnet non può recuperare i metadati con la discovery disabilitata e senza peer configurati, il messaggio indica come riprovare.

Questa anteprima copre i trasferimenti BitTorrent V1 pubblici. V2 e hybrid, torrent privati e SSL, I2P, tracker integrato e ricerca tramite plugin restano incompleti. Il setup viene distribuito senza firma Authenticode. Il comportamento di SmartScreen e l'installazione su tutte le versioni di Windows supportate richiedono prove sul sistema di destinazione.
