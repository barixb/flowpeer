# Offline world basemap

The preview embeds real Natural Earth 1:110m land boundaries. It does not invent
continent outlines, download map tiles at runtime, or send IP addresses to a map
service. Data comes from the Natural Earth project's public repository.

Source and terms:

- https://www.naturalearthdata.com/downloads/110m-physical-vectors/
- https://www.naturalearthdata.com/about/terms-of-use/
- https://github.com/nvkelso/natural-earth-vector

Natural Earth declares its map data public domain and permits commercial use.
Attribution is optional; the application can display “Made with Natural Earth”.
This status applies to the geographic data, not BurstPeer's original code.

## Exact source data

Retrieved on 2026-12-08 using the GitHub file connector:

| Source path | Git blob SHA-1 | UTF-8 bytes |
| --- | --- | ---: |
| `geojson/ne_110m_land.geojson` | `04811d72fff2701ec67587e30ad8942675b511e3` | 138160 |
| `geojson/ne_110m_admin_0_countries.geojson` | `1e6ab74c7042f97013be69ceec798be8e1aff27d` | 815562 |

The build-time conversion retains 128 land polygon rings with 5,143 vertices,
rounding source longitude/latitude to centidegrees. The renderer draws their
outlines with the same equirectangular projection used by peer markers. It does
not connect ring edges across the antimeridian and clips to the map viewport.
Political borders and small islands absent at 1:110m are not asserted.

The country anchor table preserves `LABEL_X` / `LABEL_Y` from 175 valid
`ISO_A2_EH` records. These are cartographic country label anchors, **not an IP
location, city estimate or measured client coordinate**. A country-only marker
must be labelled as a country representation. Unknown/missing country codes
return no anchor. Do not silently replace a missing country with (0, 0).

## Embedded derivative checksums

| Asset | SHA-256 |
| --- | --- |
| `world_land_centidegrees.txt` | `11343913a72bf804696899076938592cb2662702a66e3c919f6f1097cb03c1a9` |
| `country_label_anchors.csv` | `c690e789229f8b0f1a0b6670a5ecdf3829a75e77d41b83c2da24d72c5482194a` |

`scripts/build_map_assets.py` rebuilds from the two locally supplied source
GeoJSON files and checks their Git blob hashes before conversion. It performs no
network operation. The final asset files are included by the Rust desktop binary
and do not require a separate installation directory.

## Optional IP-to-country data

Country matching requires a separate actual IP-range dataset. The baseline uses
DB-IP Country Lite, a country-level estimate with reduced coverage/accuracy:

- https://db-ip.com/db/lite.php
- https://db-ip.com/db/download/ip-to-country-lite
- https://download.db-ip.com/free/dbip-country-lite-2026-12.csv.gz
- https://creativecommons.org/licenses/by/4.0/

DB-IP data is CC BY 4.0 and requires attribution: **IP Geolocation by DB-IP,
https://db-ip.com/**. The optional helper `scripts/fetch_geoip_country.py` writes
the raw range CSV to `assets/geo/dbip-country-lite.csv`, with provenance and
attribution beside it. It downloads the whole public database, not individual
IP lookups, and does not transmit peer IPs. The December 2026 official listing
reports 711,243 ranges and approximately 29.6 MB uncompressed; City Lite reports
635.3 MB and is deliberately not substituted into the bounded country loader.

The helper records local SHA-256 after HTTPS download and validates format,
range ordering, compressed/expanded limits, and row count. No signed upstream
SHA-256 is claimed. Shell DNS was unavailable in the assistant environment;
the helper is available for the user's normal local PowerShell session.
