"""Rebuild the embedded offline Natural Earth map from verified source GeoJSON.

Source files are read locally; this script never contacts the network.
Git blob hashes identify the exact upstream data used in the preview.
"""
import argparse
import hashlib
import json
from pathlib import Path

LAND_SHA = '04811d72fff2701ec67587e30ad8942675b511e3'
COUNTRIES_SHA = '1e6ab74c7042f97013be69ceec798be8e1aff27d'


def load(path, expected):
    raw = path.read_bytes()
    if len(raw) > 2 * 1024 * 1024:
        raise ValueError('GeoJSON exceeds bounded input size')
    digest = hashlib.sha1(f'blob {len(raw)}\0'.encode() + raw).hexdigest()
    if digest != expected:
        raise ValueError(f'Unexpected source Git blob: {digest}; expected {expected}')
    document = json.loads(raw)
    if document.get('type') != 'FeatureCollection':
        raise ValueError('Expected GeoJSON FeatureCollection')
    return document


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--land', type=Path, required=True)
    parser.add_argument('--countries', type=Path, required=True)
    parser.add_argument('--output', type=Path, default=Path(__file__).resolve().parents[1] / 'crates/desktop/assets')
    args = parser.parse_args()
    land, countries = load(args.land, LAND_SHA), load(args.countries, COUNTRIES_SHA)
    lines = ['# Natural Earth 1:110m land boundaries; public domain.',
             '# Longitude,latitude (degrees), round-to-centidegree; blank line separates rings.',
             '# Provenance: NATURAL_EARTH.md.']
    for feature in land['features']:
        geometry = feature['geometry']
        if geometry['type'] == 'Polygon':
            rings = geometry['coordinates']
        elif geometry['type'] == 'MultiPolygon':
            rings = [ring for polygon in geometry['coordinates'] for ring in polygon]
        else:
            raise ValueError('Expected land polygon')
        for ring in rings:
            for lon, lat in ring:
                if not (-180 <= lon <= 180 and -90 <= lat <= 90):
                    raise ValueError('Invalid geometry coordinate')
                # Match JavaScript Math.round: nearest integer, ties toward +infinity.
                import math
                lines.append(f'{math.floor(lon * 100 + .5)},{math.floor(lat * 100 + .5)}')
            lines.append('')
    anchors = ['# Natural Earth Admin0 110m LABEL_X/LABEL_Y. Country label anchors, NOT IP locations.',
               'country_code,longitude,latitude']
    rows = {}
    for feature in countries['features']:
        properties = feature['properties']
        code = properties['ISO_A2_EH']
        if len(code) == 2 and code.isascii() and code.isalpha() and code.isupper():
            if code in rows:
                raise ValueError('Duplicate country code')
            rows[code] = (properties['LABEL_X'], properties['LABEL_Y'])
    for code, (lon, lat) in sorted(rows.items()):
        anchors.append(f'{code},{lon},{lat}')
    args.output.mkdir(parents=True, exist_ok=True)
    for name, text in [('world_land_centidegrees.txt', '\n'.join(lines) + '\n'),
                       ('country_label_anchors.csv', '\n'.join(anchors) + '\n')]:
        output = args.output / name
        data = text.encode('utf-8')
        output.write_bytes(data)
        print(f'{name} {len(data)} bytes SHA-256 {hashlib.sha256(data).hexdigest()}')


if __name__ == '__main__':
    main()
