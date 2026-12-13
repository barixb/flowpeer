"""Preserve V1 sources and synthetic qualification evidence, without build caches or profiles."""
import argparse
import hashlib
import json
from pathlib import Path
import zipfile

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--output', type=Path, default=ROOT / 'deliverables/BurstPeer_V1_Source_Checkpoint_2026-12-08.zip')
parser.add_argument('--preview-number', type=int, choices=(1,2,3), default=1)
args = parser.parse_args()
OUTPUT = args.output.resolve()
OUTPUT.parent.mkdir(parents=True, exist_ok=True)
paths = set()
for name in ('Cargo.toml', 'Cargo.lock', 'rust-toolchain.toml', 'README.md'):
    paths.add(ROOT / name)
for name in ('crates', 'docs', 'scripts', 'tests', 'packaging',
             'deliverables/BurstPeer_v0.1', 'research/backend-qualification/fixtures',
             'research/backend-qualification/scripts'):
    for path in (ROOT / name).rglob('*'):
        parts = path.relative_to(ROOT).parts
        if not path.is_file() or path.is_symlink():
            continue
        if any(p.startswith('target') or p in {'.git', '__pycache__'} for p in parts):
            continue
        if path.suffix in {'.exe', '.dll', '.rlib', '.pdb', '.pyc'}:
            continue
        if 'receipt' in path.name:
            continue
        paths.add(path)
paths.add(ROOT / 'assets/BurstPeer.ico')
if args.preview_number >= 2:
    paths.update(p for p in (ROOT / 'assets/geo').glob('dbip-country-lite.*') if p.is_file() and not p.is_symlink())
for name in ('research/windows-linker-repair', 'research/v1-acceptance', 'research/installer-qualification'):
    for path in (ROOT / name).rglob('*'):
        if not path.is_file() or path.suffix not in {'.json', '.md', '.log', '.txt', '.py'}:
            continue
        parts = path.relative_to(ROOT).parts
        if any(p in {'profile', 'payload', '__pycache__'} for p in parts):
            continue
        if path.name == 'cargo-metadata.json':
            continue
        paths.add(path)
if args.preview_number == 2:
    for path in (ROOT / 'research/v2-preview').rglob('*'):
        if path.is_file() and path.suffix in {'.json','.txt','.log','.md'} and not any(p in {'profile','payload'} for p in path.relative_to(ROOT).parts):
            paths.add(path)
records = []
with zipfile.ZipFile(OUTPUT, 'x', zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
    for path in sorted(paths):
        data = path.read_bytes()
        name = path.relative_to(ROOT).as_posix()
        archive.writestr(name, data)
        records.append({'path': name, 'bytes': len(data), 'sha256': hashlib.sha256(data).hexdigest()})
    manifest = {'kind': 'development-checkpoint-not-final-release',
                'date': '2026-12-09' if args.preview_number == 3 else '2026-12-08', 'windows_build': 'PASS',
                'runtime_evidence': 'See raw reports and current preview document; no blanket PASS inferred',
                'preview_number': args.preview_number,
                'gui_visual_test': 'NOT_RUN', 'files': records,
                'excluded': 'Build outputs, caches, personal profiles, toolchains and third-party source trees'}
    archive.writestr('CHECKPOINT_MANIFEST.json', json.dumps(manifest, indent=2))
with zipfile.ZipFile(OUTPUT) as archive:
    assert archive.testzip() is None
    assert len(archive.namelist()) == len(set(archive.namelist()))
    for record in records:
        assert hashlib.sha256(archive.read(record['path'])).hexdigest() == record['sha256']
print(json.dumps({'path': str(OUTPUT), 'bytes': OUTPUT.stat().st_size,
                  'sha256': hashlib.sha256(OUTPUT.read_bytes()).hexdigest(), 'files': len(records) + 1}))
