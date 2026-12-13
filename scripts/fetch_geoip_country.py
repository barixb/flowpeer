"""Fetch DB-IP's public Country Lite dataset for offline lookup (never sends peer IPs).

Only the selected monthly whole-database URL is contacted. Output is bounded,
validated and written atomically; an existing dataset is never overwritten.
DB-IP data is CC BY 4.0 and requires attribution (saved beside the dataset).
"""
import argparse
import csv
import gzip
import hashlib
import ipaddress
import io
import json
from pathlib import Path
import re
import tempfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
MAX_COMPRESSED = 40 * 1024 * 1024
MAX_EXPANDED = 64 * 1024 * 1024
MAX_ROWS = 1_000_000


def expand_and_validate(archive, destination):
    expanded = 0
    rows = 0
    with gzip.GzipFile(fileobj=archive) as source, destination.open('xb') as output:
        while chunk := source.read(1024 * 1024):
            expanded += len(chunk)
            if expanded > MAX_EXPANDED:
                raise ValueError('Expanded dataset exceeds 64 MiB')
            output.write(chunk)
    previous = {4: -1, 6: -1}
    with destination.open('r', encoding='utf-8-sig', newline='') as source:
        for row in csv.reader(source):
            if len(row) != 3:
                raise ValueError('Expected DB-IP Country Lite start,end,country rows')
            start, end = ipaddress.ip_address(row[0]), ipaddress.ip_address(row[1])
            if start.version != end.version or int(start) > int(end):
                raise ValueError('Invalid IP range')
            if int(start) <= previous[start.version]:
                raise ValueError('Overlapping or unsorted IP ranges')
            previous[start.version] = int(end)
            if not re.fullmatch('[A-Z]{2}', row[2]):
                raise ValueError('Invalid country code')
            rows += 1
            if rows > MAX_ROWS:
                raise ValueError('Dataset exceeds one million records')
    if not rows:
        raise ValueError('Empty country database')
    return expanded, rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--release', default='2026-12', help='Official monthly release YYYY-MM')
    parser.add_argument('--output', type=Path, default=ROOT / 'assets/geo/dbip-country-lite.csv')
    parser.add_argument('--archive', type=Path, help='Use an already downloaded .csv.gz; no network')
    args = parser.parse_args()
    if not re.fullmatch(r'20[0-9]{2}-(0[1-9]|1[0-2])', args.release):
        parser.error('Invalid release month')
    output = args.output.resolve()
    if output.exists():
        parser.error(f'Output already exists: {output}; select a new output path')
    output.parent.mkdir(parents=True, exist_ok=True)
    url = f'https://download.db-ip.com/free/dbip-country-lite-{args.release}.csv.gz'
    archive_hash = hashlib.sha256()
    compressed = 0
    # Temp work remains in the explicitly selected output directory.
    with tempfile.TemporaryDirectory(prefix='dbip-fetch-', dir=output.parent) as temporary:
        staging = Path(temporary)
        archive_path = staging / 'country.csv.gz'
        if args.archive:
            incoming = args.archive.open('rb')
        else:
            request = urllib.request.Request(url, headers={'User-Agent': 'BurstPeer-GeoIP-Setup/0.2'})
            incoming = urllib.request.urlopen(request, timeout=30)
        with incoming, archive_path.open('xb') as archive:
            while chunk := incoming.read(1024 * 1024):
                compressed += len(chunk)
                if compressed > MAX_COMPRESSED:
                    raise ValueError('Compressed archive exceeds 40 MiB')
                archive_hash.update(chunk)
                archive.write(chunk)
        candidate = staging / 'country.csv'
        with archive_path.open('rb') as archive:
            expanded, rows = expand_and_validate(archive, candidate)
        content_hash = hashlib.sha256(candidate.read_bytes()).hexdigest()
        candidate.rename(output)
    receipt = {'source': url, 'release': args.release, 'license': 'CC BY 4.0',
               'license_url': 'https://creativecommons.org/licenses/by/4.0/',
               'attribution': 'IP Geolocation by DB-IP, https://db-ip.com/',
               'compressed_bytes': compressed, 'expanded_bytes': expanded, 'records': rows,
               'archive_sha256': archive_hash.hexdigest(), 'csv_sha256': content_hash,
               'output': str(output), 'precision': 'country only; no city or peer coordinates',
               'acquisition': 'local archive' if args.archive else 'official HTTPS download',
               'hash_note': 'SHA-256 recorded locally after TLS download; no independently signed digest claimed'}
    output.with_suffix('.provenance.json').write_text(json.dumps(receipt, indent=2) + '\n', encoding='utf-8')
    output.with_suffix('.LICENSE.txt').write_text(
        'IP Geolocation by DB-IP\nhttps://db-ip.com/\n'
        'DB-IP Country Lite, Creative Commons Attribution 4.0 International\n'
        'https://creativecommons.org/licenses/by/4.0/\n'
        'Country-only estimate; reduced coverage and accuracy.\n', encoding='utf-8')
    print(json.dumps({'status': 'READY', **receipt}, indent=2))


if __name__ == '__main__':
    main()
