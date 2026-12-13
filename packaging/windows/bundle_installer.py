"""Wrap a qualified Windows setup and exact-hash reports for delivery."""
import argparse
import hashlib
import json
from pathlib import Path
import zipfile

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--setup', type=Path, required=True)
    parser.add_argument('--stage', type=Path, required=True)
    parser.add_argument('--lifecycle', type=Path, required=True)
    parser.add_argument('--discovery', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    lifecycle = json.loads(args.lifecycle.read_text(encoding='utf-8'))
    discovery = json.loads(args.discovery.read_text(encoding='utf-8'))
    acceptance = json.loads((args.stage / 'qualification.json').read_text(encoding='utf-8'))
    setup_bytes = args.setup.read_bytes()
    if lifecycle['status'] != 'PASS' or lifecycle['setup_sha256'] != hashlib.sha256(setup_bytes).hexdigest():
        raise ValueError('Setup does not match passed lifecycle evidence')
    if discovery['status'] != 'PASS' or discovery['binary_sha256'] != acceptance['binary_sha256']:
        raise ValueError('Discovery does not match qualified CLI')
    payload = {args.setup.name: setup_bytes,
               'LEGGIMI.txt': (args.stage / 'LEGGIMI.txt').read_bytes(),
               'BUILD_STATUS.md': (args.stage / 'BUILD_STATUS.md').read_bytes(),
               'qualification-transfer.json': (args.stage / 'qualification.json').read_bytes(),
               'qualification-discovery.json': args.discovery.read_bytes(),
               'installer-lifecycle.json': args.lifecycle.read_bytes()}
    payload['SHA256SUMS'] = ''.join(f'{hashlib.sha256(data).hexdigest()}  {name}\n' for name, data in sorted(payload.items())).encode('utf-8')
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(args.output, 'x') as archive:
        for name, data in payload.items():
            archive.writestr(name, data, compress_type=zipfile.ZIP_STORED if name.endswith('.exe') else zipfile.ZIP_DEFLATED)
    with zipfile.ZipFile(args.output) as archive:
        assert archive.testzip() is None
        assert set(archive.namelist()) == set(payload)
        for name, data in payload.items():
            assert archive.read(name) == data
    print(json.dumps({'file': str(args.output.resolve()), 'bytes': args.output.stat().st_size,
                      'sha256': hashlib.sha256(args.output.read_bytes()).hexdigest()}))

if __name__ == '__main__':
    main()
