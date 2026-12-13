# A07 — consegna locale

6 dicembre 2026. Lavoro autonomo autorizzato nel contesto dello sviluppo completo. Baseline di progetto 0.1 revisione requisiti 2. A00 rimane BLOCKED: queste prove locali non dimostrano trasferimento torrent, protocollo, throughput o assenza di leak del motore.

Realizzati:

- Provider GeoIP CSV locale con IPv4/IPv6, longest prefix, coordinate opzionali, livello geografico e raggio non inventati, limiti parser e classificazione di reti speciali.
- Cache LRU positiva/negativa limitata, worker asincrono con code limitate e contatore risposte perse, collegamento alla connessione/sessione e rifiuto delle risposte tardive.
- Telemetria aggregata sempre raccolta, dettagli solo con lease attiva, campioni limitati e perdite esplicite.
- Trace su file con durata, filtro, limite singolo/globale, stop/flush, retention dei file posseduti e oscuramento.
- Registro estendibile delle risorse e metriche OS esplicitamente indisponibili ove non implementate.

## Test effettivi

Le crate contracts, geolocation e observability sono state compilate direttamente con rustc 1.100.0 GNU Windows perché i due nuovi membri non erano ancora stati aggiunti dal coordinatore al workspace. Non è stato modificato Cargo.toml root dopo l'handoff A01. Script riproducibile: [run-standalone.ps1](../../tests/observability/run-standalone.ps1).

| Suite | Esito | Prova |
|---|---|---|
| geolocation | PASS — 8 test | CIDR, IPv6/mapped, assenze, input malevoli, cache negativa/LRU, disconnect/generation, thread/queue e batch 10k |
| observability | PASS — 9 test | Aggregati senza viste, lease/perdite, trace budget/durata/retention, cap globale, filtri/redaction, scope assente, registry e OS assenti |
| clippy-driver geolocation -D warnings | PASS | Esecuzione diretta sul modulo, non pipeline CI |
| clippy-driver observability -D warnings | PASS | Una segnalazione collapsible_if corretta prima dell'esito finale |
| rustfmt | PASS | Applicato ai file dei due moduli |

Le esecuzioni dei 10.000 lookup su dataset CSV sintetico hanno impiegato circa 31,5–35,9 ms; la riconciliazione di 10.000 risposte con 10.000 peer circa 12,0–13,7 ms. Questi pochi run debug locali, senza rendering o rete, non sono un benchmark del motore o una soglia di performance del prodotto. Cache mantenuta entro 1024 voci nel test. I dati fittizi non sono incorporati come dataset reale. Lo script standalone è stato eseguito integralmente con esito PASS dei 17 test, con log in target/a07/standalone.

## Limiti aperti

Integrazione application/desktop/API non eseguita qui; nessun database GeoIP o asset cartografico di terzi distribuito; nessuna thread/process CPU time o memoria residente misurata; retention cross-process da completare con inventario durevole; provider di terzi bloccante non può essere forzatamente terminato; autorizzazione completa junction/reparse affidata allo storage. Le registrazioni temporanee rispettano i budget verificati sui file creati dal manager; l'isolamento tra processi concorrenti sullo stesso root non è ancora implementato. Non è consentito presentare questi moduli come prova che l'intero prodotto è finito.

Alle ultime verifiche di coordinamento, il genitore e diversi agenti risultavano interrotti per limite di utilizzo del servizio. Il codice locale e questa consegna sono mantenuti per la ripresa. Non è un errore delle crate e non cambia l'esito A00.

## File e handoff

Ownership completata: crates/geolocation, crates/observability, docs/metrics, tests/observability. Nessun file vendor, profilo qBittorrent, baseline o finestra utente modificati. Nessun contributo di terzi copiato in questi moduli; nessuna pubblicazione esterna. Il workspace non aveva commit Git base.

Il coordinatore aggiunga i due membri ai members e lanci cargo test/clippy dei package e i test integrati. Poi colleghi AsyncGeoWorker ai peer con generation corretta, TelemetryHub.capture agli snapshot e TraceManager.stop_all alla chiusura. [Documentazione e API](README.md).
