# API development status

The API is disabled until a user explicitly starts `burstpeer-cli serve` with a profile, loopback address and token file. Importing crates and running tests never opens a listener. DNS, external HTTP and remote/LAN API binding are not implemented. Transfer engine qualification remains BLOCKED.

Every request requires `Authorization: Bearer <token>` and an exact loopback Host with port. Tokens are user-provided files containing 32–512 printable ASCII characters; credentials are not accepted in URLs or logged. Browser Origin and Sec-Fetch-Site requests, duplicate headers, transfer encodings, oversized bodies and HTTP pipelining are rejected. Only one request per connection is supported; read/write timeouts are three seconds. Native local tooling is the supported caller.

Implemented native endpoints:

| Method | Path | Semantics |
| --- | --- | --- |
| GET | /api/v1/session | Revisioned real catalog snapshot and honest capabilities; no synthetic peers |
| GET | /api/v1/torrents | Same session envelope, including torrent list |
| GET | /api/v1/capabilities | Same session envelope, including capability list |
| GET | /api/v1/settings | Requested settings; absent applied engine values remain null |
| POST | /api/v1/settings | UTF-8 `key<TAB>value`, one setting per request |

The qBittorrent adapter currently exposes only GET `/api/v2/app/version` and GET `/api/v2/transfer/info`, with the same Bearer/Host checks. It is not a full qBittorrent authentication or API implementation. Absent rates are null, with `burstpeer_absence=backend_blocked`; clients requiring numeric rates must treat this subset as incompatible. Other endpoints return 404.

HTTP codec/auth unit tests run headlessly. Listener integration remains BLOCKED by Windows socket restrictions; passing codec tests does not establish a working network service. Native operation submission/query, streaming events, full qBittorrent compatibility subset and rate limiting remain pending.
