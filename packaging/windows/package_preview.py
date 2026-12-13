"""Original stdlib-only portable preview packager. Never executes a binary."""
import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import struct
import sys
import zipfile

ROOT = Path(__file__).resolve().parents[2]
DEFAULT_OUTPUT = ROOT / 'deliverables/BurstPeer-v0.1.0-v1-preview-windows-x64.zip'

class PE:
    def __init__(self, path):
        self.path = Path(path)
        self.data = self.path.read_bytes()
        if self.data[:2] != b'MZ' or len(self.data) < 64:
            raise ValueError(f'{path}: missing DOS/PE signature')
        pe = self.u32(0x3c)
        if self.slice(pe, 4) != b'PE\0\0':
            raise ValueError(f'{path}: invalid PE signature')
        machine, count, _, _, _, optional_size, flags = self.unpack('<HHIIIHH', pe + 4)
        self.optional = pe + 24
        if machine != 0x8664 or self.u16(self.optional) != 0x20b or not flags & 2:
            raise ValueError(f'{path}: expected executable x64 PE32+')
        if optional_size < 112 or count == 0 or count > 96:
            raise ValueError(f'{path}: malformed PE header')
        self.slice(self.optional, optional_size)
        self.image_base = self.unpack('<Q', self.optional + 24)[0]
        self.header_size = self.u32(self.optional + 60)
        directories = self.u32(self.optional + 108)
        if directories > (optional_size - 112) // 8:
            raise ValueError(f'{path}: data directories exceed optional header')
        self.directories = [self.unpack('<II', self.optional + 112 + i * 8) for i in range(directories)]
        self.sections = []
        table = self.optional + optional_size
        for i in range(count):
            section = table + i * 40
            self.slice(section, 40)
            virtual_size, rva, raw_size, raw_offset = self.unpack('<IIII', section + 8)
            self.slice(raw_offset, raw_size)
            self.sections.append((rva, virtual_size, raw_offset, raw_size))

    def slice(self, offset, length):
        if offset < 0 or length < 0 or offset + length > len(self.data):
            raise ValueError(f'{self.path}: truncated PE structure')
        return self.data[offset:offset + length]

    def unpack(self, fmt, offset):
        return struct.unpack(fmt, self.slice(offset, struct.calcsize(fmt)))

    def u16(self, offset): return self.unpack('<H', offset)[0]
    def u32(self, offset): return self.unpack('<I', offset)[0]

    def file_offset(self, rva, size=1):
        if 0 <= rva < self.header_size and rva + size <= self.header_size:
            self.slice(rva, size)
            return rva
        for start, _, raw, length in self.sections:
            if start <= rva and rva + size <= start + length:
                self.slice(raw + rva - start, size)
                return raw + rva - start
        raise ValueError(f'{self.path}: RVA 0x{rva:x} outside raw image')

    def name(self, rva):
        offset = self.file_offset(rva)
        end = self.data.find(b'\0', offset, min(offset + 512, len(self.data)))
        if end < 0:
            raise ValueError(f'{self.path}: unterminated import name')
        value = self.data[offset:end].decode('ascii')
        if not value.lower().endswith('.dll') or any(c in value for c in '/\\:') or value in ('', '.', '..'):
            raise ValueError(f'{self.path}: unsafe import name {value!r}')
        return value

    def imports(self):
        result = []
        for directory_index, size, kind in ((1, 20, 'import'), (13, 32, 'delay_import')):
            if directory_index >= len(self.directories):
                continue
            rva, directory_size = self.directories[directory_index]
            if not rva and not directory_size:
                continue
            if not rva or directory_size < size:
                raise ValueError(f'{self.path}: malformed {kind} directory')
            terminated = False
            for position in range(0, directory_size - size + 1, size):
                offset = self.file_offset(rva + position, size)
                descriptor = self.slice(offset, size)
                if not any(descriptor):
                    terminated = True
                    break
                if kind == 'import':
                    name_rva = self.u32(offset + 12)
                else:
                    attributes, name_rva = self.unpack('<II', offset)
                    if attributes & ~1:
                        raise ValueError(f'{self.path}: unknown delay-import attributes')
                    if not attributes & 1:
                        name_rva -= self.image_base
                result.append({'name': self.name(name_rva), 'kind': kind})
            if not terminated:
                raise ValueError(f'{self.path}: missing {kind} descriptor terminator')
        return result


def system_import(name):
    lower = name.lower()
    if lower.startswith(('api-ms-', 'ext-ms-')):
        return 'Windows API-set virtual DLL'
    system32 = Path(os.environ.get('SystemRoot', r'C:\Windows')) / 'System32'
    if (system32 / name).is_file():
        return 'present in Windows System32'
    return None


def safe_name(name):
    p = PurePosixPath(name)
    if p.is_absolute() or '\\' in name or ':' in name or any(part in ('', '.', '..') for part in name.split('/')):
        raise ValueError(f'Unsafe archive name: {name}')
    reserved = {'con', 'prn', 'aux', 'nul', *(f'com{i}' for i in range(1, 10)), *(f'lpt{i}' for i in range(1, 10))}
    if any(ord(c) < 32 or c in '<>"|?*' for c in name) or any(part.split('.')[0].casefold() in reserved for part in p.parts):
        raise ValueError(f'Unsafe Windows archive name: {name}')
    if any(part.rstrip(' .') != part for part in p.parts):
        raise ValueError(f'Unsafe Windows archive name: {name}')
    return name


def collect(binary_dir, notices, allowed_runtimes=(), executable_names=("BurstPeer.exe", "burstpeer-cli.exe")):
    allowed_runtimes = {name.casefold() for name in allowed_runtimes}
    for name in allowed_runtimes:
        safe_name(name)
        if "/" in name or not name.endswith(".dll"):
            raise ValueError(f"Runtime authorization must name a DLL basename: {name}")
    files, imports = {}, []
    def add(name, path):
        safe_name(name)
        if name.casefold() in {n.casefold() for n in files}:
            raise ValueError(f'Duplicate archive name: {name}')
        if not path.is_file() or path.is_symlink():
            raise ValueError(f'Required regular file missing: {path}')
        files[name] = path
    pending = []
    for name in executable_names:
        path = binary_dir / name
        add(name, path)
        pending.append(path)
    seen = set()
    while pending:
        path = pending.pop()
        key = path.name.casefold()
        if key in seen:
            continue
        seen.add(key)
        for entry in PE(path).imports():
            reason = system_import(entry['name'])
            record = {'binary': path.name, **entry, 'system_reason': reason}
            imports.append(record)
            if reason:
                continue
            # Only explicit adjacent runtime files are eligible; never scan a toolchain.
            if entry['name'].casefold() not in allowed_runtimes:
                raise ValueError(f"Unapproved non-system runtime {entry['name']} imported by {path.name}; inspect it and explicitly authorize with --runtime-dll NAME")
            runtime = binary_dir / entry['name']
            if not runtime.is_file():
                raise ValueError(f"Missing non-system runtime {entry['name']} imported by {path.name}; supply the exact validated DLL beside the binaries")
            if runtime.name.casefold() not in seen:
                if runtime.name.casefold() not in {n.casefold() for n in files}:
                    add(runtime.name, runtime)
                pending.append(runtime)
    required = ('scripts/verify-v1-acceptance.ps1', 'tests/acceptance-v1/run_acceptance.py',
                'tests/acceptance-v1/test_evidence_criteria.py',
                'research/backend-qualification/scripts/wire_peer.py',
                'research/backend-qualification/fixtures/fixture.json',
                'research/backend-qualification/fixtures/payload.bin',
                'research/backend-qualification/fixtures/v1.torrent',
                'docs/V1_PREVIEW_2026-12-08.md',
                'research/v1-acceptance/README.md')
    for name in required:
        add(name, ROOT / name)
    if notices and notices.exists():
        if not notices.is_dir() or notices.is_symlink():
            raise ValueError('Notices must be a regular directory')
        for path in sorted(notices.rglob('*')):
            if path.is_symlink():
                raise ValueError(f'Symlink in notices: {path}')
            if path.is_file():
                add('THIRD-PARTY-NOTICES/' + path.relative_to(notices).as_posix(), path)
    return files, imports


USER_README = '''# BurstPeer 0.1.0 — Windows x64 V1 preview

Extract the complete ZIP into a writable folder before use. `BurstPeer.exe` is the desktop application. It creates its own `BurstPeer-profile` next to the executable; choose a different profile explicitly with `--profile DIRECTORY`. `burstpeer-cli.exe --help` displays headless commands. Your qBittorrent settings and profile are not imported.

This is a development preview with the first V1 transfer integration. It is not the finished release. Independent wire interoperability, process-restart recovery and rate-limit qualification remain pending until an acceptance report explicitly says PASS. Building or packaging successfully does not establish those runtime results. V2/hybrid transfers, broader discovery qualification, I2P, SSL torrents, embedded tracker and other final-scope functions remain planned and are not represented as delivered here.

For controlled acceptance, install Python 3 and run from PowerShell in this extracted folder:

```powershell
python .\\tests\\acceptance-v1\\run_acceptance.py --binary .\\burstpeer-cli.exe --output .\\qualification-v1
```

This uses only the included synthetic 8 MiB fixture and independent loopback Python peer. It creates new test profiles and logs, opens no GUI and touches no personal torrent profile. Exit 0 means PASS, exit 1 FAIL, exit 2 BLOCKED by host policy. See `research/v1-acceptance/README.md` for exact measurements and limitations. The application executable is never launched automatically by the package or packager.

`manifest.json` records SHA-256 and length of every other packaged file plus actual normal/delay PE imports. `SHA256SUMS` also covers that manifest. Verify hashes before running executables. No code signing or legal audit is claimed. Third-party notices, when provided, are under `THIRD-PARTY-NOTICES`. The licensing/distribution decision for original application code remains the owner's decision; inclusion in this preview does not declare that code open source.
'''


PREVIEW_TWO_README = '''# BurstPeer - seconda preview Windows x64

Estrai tutto lo ZIP in una cartella scrivibile e avvia BurstPeer.exe. Il programma
crea BurstPeer-profile nella stessa cartella. Per scegliere un profilo BurstPeer
esistente puoi usare --profile DIRECTORY; nessuna impostazione qBittorrent viene importata.

Aggiungi un .torrent con Sfoglia/Esplora file, scegli la cartella di destinazione
e conferma Aggiungi e avvia. Il magnet usa la stessa scelta della destinazione.
Scegli un disco con spazio sufficiente. Un file esistente di lunghezza diversa
viene segnalato senza essere troncato o eliminato automaticamente.

Impostazioni: finestra separata, suddivisa per categoria. Lingua, scala e limiti
sono disponibili li. Il menu Azioni contiene avvia, ferma e verifica. Dal menu
Colonne scegli i campi; trascina i bordi delle intestazioni per cambiarne la
larghezza. Puoi nascondere la navigazione e comprimere/ridimensionare i dettagli.
Queste preferenze visive restano per la sessione corrente.

Mappa: cartina Natural Earth incorporata e DB-IP Country Lite locale incluso.
I punti solo-paese rappresentano il paese, senza attribuire una citta al peer.
La mappa mostra le connessioni attive: dopo la disconnessione i peer scompaiono.
Aprendo la mappa, il client rileva il proprio IP pubblico tramite HTTPS
api.ipify.org; puoi disattivarlo in Impostazioni > geo e usare IP o coordinate
manuali. Nessun IP dei peer viene inviato ai servizi geografici. VPN/proxy possono
far rappresentare la posizione dell'intermediario. Seleziona un punto o una riga
per i dati del peer. I dati non esposti dal motore restano esplicitamente assenti.

Stato effettivo e limiti: docs/V2_PREVIEW_2026-12-08.md. I test grafici headless
non provano il comportamento visivo dei popup Windows o della chiamata HTTPS.
Questa seconda preview usa ancora il primo motore torrent V1: non significa
supporto ai trasferimenti BitTorrent V2/hybrid, SSL, I2P o al tracker integrato.

Collaudo indipendente, dati sintetici e localhost soltanto (Python 3):
python .\\tests\\acceptance-v1\\run_acceptance.py --binary .\\burstpeer-cli.exe --output .\\qualification-preview-2

manifest.json e SHA256SUMS permettono di verificare i file del pacchetto.
Nessuna firma del codice o certificazione di distribuzione finale dichiarata.
Avvisi delle dipendenze in THIRD-PARTY-NOTICES. DB-IP Country Lite e CC BY 4.0:
IP Geolocation by DB-IP, https://db-ip.com/ ; licenza e provenienza in assets/geo.
Natural Earth e di pubblico dominio, provenienza in crates/desktop/assets/NATURAL_EARTH.md.
Il codice applicativo originale resta destinato alla distribuzione proprietaria.
'''

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary-dir', type=Path, required=True)
    parser.add_argument('--output', type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument('--notices', type=Path, default=ROOT / 'research/preview-notices')
    parser.add_argument('--runtime-dll', action='append', default=[], metavar='NAME', help='Explicitly authorize an inspected adjacent non-system DLL (repeatable)')
    parser.add_argument('--check-only', action='store_true', help='Inspect binaries and inputs; write no archive')
    parser.add_argument('--qualification-report', type=Path, help='Include verified combined local V1 evidence for this exact CLI binary')
    parser.add_argument('--preview-number', type=int, choices=(1, 2), default=1)
    args = parser.parse_args()
    files, imports = collect(args.binary_dir.resolve(), args.notices.resolve(), args.runtime_dll)
    payload = {name: path.read_bytes() for name, path in files.items()}
    if args.preview_number == 2:
        additions = ['docs/V2_PREVIEW_2026-12-08.md', 'docs/V2_STORAGE_DIAGNOSTICS_2026-12-08.md',
                     'crates/desktop/assets/NATURAL_EARTH.md', 'scripts/fetch_geoip_country.py',
                     'research/v2-preview/geolocation-qualification.json']
        additions += [p.relative_to(ROOT).as_posix() for p in (ROOT / 'assets/geo').glob('dbip-country-lite.*') if p.is_file()]
        if 'assets/geo/dbip-country-lite.csv' not in additions:
            raise ValueError('Preview 2 requires its offline country database')
        for name in additions:
            path = ROOT / name
            if not path.is_file() or path.is_symlink():
                raise ValueError(f'Preview 2 file missing: {name}')
            payload[safe_name(name)] = path.read_bytes()
    qualification = 'PENDING; only an explicit acceptance report PASS establishes runtime qualification'
    if args.qualification_report:
        evidence = json.loads(args.qualification_report.read_text(encoding='utf-8'))
        required_tests = {'download_stop_new_process_resume', 'upload_to_independent_python_peer',
                          'upload_payload_limit_524288', 'upload_payload_limit_1048576',
                          'download_payload_limit_524288', 'download_payload_limit_1048576',
                          'upload_two_rates_distinguishable', 'download_two_rates_distinguishable'}
        if (evidence.get('status') != 'PASS'
                or evidence.get('binary_sha256') != hashlib.sha256(payload['burstpeer-cli.exe']).hexdigest()
                or {t['name'] for t in evidence.get('tests', [])} != required_tests
                or any(t['status'] != 'PASS' for t in evidence['tests'])):
            raise ValueError('Qualification report does not cover this binary and all required local V1 cases')
        payload['qualification/combined-local-v1.json'] = args.qualification_report.read_bytes()
        for source in evidence.get('sources', []):
            path = ROOT / source['path']
            data = path.read_bytes()
            if hashlib.sha256(data).hexdigest() != source['sha256']:
                raise ValueError('Qualification source digest mismatch')
            payload[safe_name(source['path'])] = data
        qualification = 'PASS: combined synthetic localhost V1 acceptance only; visual GUI and public swarm qualification remain open'
    payload['README.md'] = USER_README.encode('utf-8')
    if args.preview_number == 2:
        payload['README.md'] = PREVIEW_TWO_README.encode('utf-8')
    if args.qualification_report:
        payload['README.md'] += ('\nLocal V1 acceptance evidence is included in qualification/combined-local-v1.json. '
                                'All eight controlled cases report PASS for this exact CLI binary. '
                                'The desktop window has not been opened or visually tested.\n').encode('utf-8')
    manifest = {'product': 'BurstPeer', 'version': f'0.1.0-preview-{args.preview_number}', 'platform': 'Windows x64',
                'qualification': qualification,
                'legal_audit': 'not performed', 'pe_imports': imports,
                'files': {name: {'bytes': len(data), 'sha256': hashlib.sha256(data).hexdigest()} for name, data in sorted(payload.items())}}
    payload['manifest.json'] = (json.dumps(manifest, indent=2) + '\n').encode('utf-8')
    payload['SHA256SUMS'] = ''.join(f'{hashlib.sha256(data).hexdigest()}  {name}\n' for name, data in sorted(payload.items())).encode('utf-8')
    if args.check_only:
        print(json.dumps({'status': 'CHECKED_NOT_PACKAGED', 'file_count': len(payload), 'pe_imports': imports}, indent=2))
        return
    output = args.output.resolve()
    if output.exists():
        raise ValueError(f'Output already exists; choose a new path: {output}')
    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, 'x', compression=zipfile.ZIP_DEFLATED, compresslevel=6) as archive:
        for name, data in sorted(payload.items()):
            archive.writestr(safe_name(name), data)
    with zipfile.ZipFile(output) as archive:
        names = archive.namelist()
        if len({n.casefold() for n in names}) != len(names) or set(names) != set(payload):
            raise ValueError('ZIP contains duplicates or unexpected entries')
        for name in names:
            safe_name(name)
            if hashlib.sha256(archive.read(name)).digest() != hashlib.sha256(payload[name]).digest():
                raise ValueError(f'ZIP content mismatch: {name}')
        if archive.testzip() is not None:
            raise ValueError('ZIP CRC verification failed')
    print(json.dumps({'status': 'PACKAGED_LOCAL_V1_ACCEPTANCE_PASS' if args.qualification_report else 'PACKAGED_PREVIEW_NOT_RUNTIME_QUALIFIED', 'output': str(output),
                      'sha256': hashlib.sha256(output.read_bytes()).hexdigest(), 'files': len(payload)}, indent=2))

if __name__ == '__main__':
    try:
        main()
    except (OSError, ValueError, UnicodeError, struct.error, zipfile.BadZipFile) as error:
        print(f'Packaging refused: {error}', file=sys.stderr)
        raise SystemExit(1)
