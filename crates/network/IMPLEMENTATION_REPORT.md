# A04 — confine di rete

Implementazione Rust std originale di validazione route e TCP connector diretto/SOCKS5 RFC1928, con timeout. SOCKS5 invia i nomi al proxy ed evita risoluzione DNS locale dei target. Il proxy deve essere un indirizzo IP già scelto. Autenticazione SOCKS5 non implementata: si accetta esclusivamente il metodo no-auth e si rifiuta qualsiasi alternativa; credenziali non vengono registrate.

Binding IP/interfaccia richiesto, UDP/uTP/discovery, HTTPS/TLS, torrent SSL e SAM I2P sono esplicitamente indisponibili nel connector. Non viene effettuato fallback diretto o plaintext. Una policy centralizzata rifiuta per i torrent privati peer DHT/PEX/LSD/manuali e tracker globali/non autorizzati. Questa policy non è ancora innestata in un motore di trasferimento reale.

**6 test PASS** compilati/eseguiti con rustc: exchange SOCKS5 hostname, errori auth/status/troncamento, route fail-closed, DNS locale vietato senza proxy remoto, ammissione privata incluse fonti manuali/globali, input hostname/famiglie. Questi sono test codec/policy e non test di assenza leak sul wire.

Probe reale loopback: TCP IPv4/IPv6 BLOCKED10013; UDP IPv4/IPv6 BLOCKED10060. Quindi connessione proxy reale, cattura traffico, perdita VPN e interoperabilità restano BLOCKED/NOT_RUN.

API: `NetworkProfile::plan(purpose,destination)` e `connect_tcp(...)`; `socks5_connect(&mut impl Read+Write,&Destination)`; `DiscoveryPolicy::admit_peer/admit_tracker`.
