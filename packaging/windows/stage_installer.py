"""Build an immutable installer stage from qualified binaries and checked notices."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
from package_preview import collect, safe_name

ROOT = Path(__file__).resolve().parents[2]
README = '''flowpeer 0.1.0 - Preview 8 per Windows x64

Installa flowpeer e aprilo dal menu Start. Scegli un file .torrent o incolla un
magnet, scegli una cartella con spazio sufficiente e conferma Aggiungi e avvia.
I magnet richiedono tracker o DHT raggiungibili per trovare i peer.

Tasto destro: avvia, ferma, ricontrolla, riannuncia, riavvia, categoria/tag, rimuovi.
Ricerca, filtri per stato/categoria/tag e colonne ordinabili; Azzera filtri ripristina tutto.
Anteprima torrent e magnet con scelta file prima del download, cartella e
rimozione automatica facoltativa al completamento, conservando i file.
Contenuto: albero con root e cartelle richiudibili, selezione di file o cartelle.
Ogni cambio di selezione in Contenuto richiede Conferma; Annulla non modifica il download.
Aggiungi torrent e dettagli peer sono finestre indipendenti spostabili sullo schermo.
I box mappa si aprono accanto all'icona: peer 300 x 280, client 280 x 180 punti.
Le dimensioni di Aggiungi torrent restano 760 x 570 punti; aspetto aggiornato.
Velocita: grafico di 60 secondi, scala MiB/s, griglia e legenda download/upload.
Nome e nuovo logo: flowpeer. I profili BurstPeer esistenti vengono riutilizzati.
Dettagli peer: bandiera, stato, velocita, dati serviti e file selezionati.
Colori degli stati modificabili in Impostazioni > Colori stato.
Intestazioni squadrate, icone del grafico vettoriali, IP e occhio centrati.
Al primo avvio la finestra principale usa un formato piu largo (1500 x 860).
Disposizione, larghezze colonne, scheda dettagli, cartelle chiuse e geometria
vengono salvate. Ogni avvio mostra Trasferimenti; i popup restano chiusi.
Doppio clic su un torrent: apre la cartella di destinazione.
Le priorita dei singoli pezzi non sono modificabili con questo motore.
La lingua scelta nel setup viene applicata e resta modificabile nelle impostazioni.
Impostazioni: lingua, tema chiaro/scuro, scala e pannelli vengono salvati.
I limiti download/upload effettivi sono distinti dai parametri avanzati richiesti.
Mappa: cartografia OpenStreetMap con zoom stradale e fallback Natural Earth offline.
Le tessere visibili vengono richieste a tile.openstreetmap.org e conservate in cache.
Geolocalizzazione approssimata dei peer tramite DB-IP Country Lite incluso.
L'IP pubblico del client viene rilevato con api.ipify.org e mostrato nella barra di stato;
il comportamento e configurabile nella categoria geo. Gli IP dei peer non sono
inviati ai servizi geografici. I punti di paese non sono posizioni precise.

Per una nuova installazione, il profilo e salvato in %LOCALAPPDATA%/flowpeer/profile.
Un precedente profilo portable BurstPeer-profile adiacente all'eseguibile viene mantenuto.
Se presente, viene riutilizzato anche %LOCALAPPDATA%/BurstPeer/profile.
La disinstallazione conserva profilo e contenuti scaricati. Nessuna impostazione
di qBittorrent viene importata. Il programma non si avvia con Windows.

Questa e una build di valutazione: trasferimenti pubblici BitTorrent V1.
V2/hybrid, torrent privati/SSL, I2P, tracker integrato e ricerca tramite plugin
non sono completati. BUILD_STATUS.md descrive i limiti reali del motore.
L'installer non e una dichiarazione di completamento dell'intero progetto.
Il collaudo visivo interattivo resta incompleto. La build non e firmata.
Il codice applicativo originale e privato. Licenze e attribuzioni delle
dipendenze sono incluse in THIRD-PARTY-NOTICES; quelle geografiche in assets/geo.

English: Windows evaluation build, BitTorrent V1. Choose a destination before
starting. Start/stop/recheck, keep-data removal, file selection and saved UI
preferences are available. Advanced final-scope features remain incomplete.
Uninstall preserves profiles and downloaded content. See qualification.json
and BUILD_STATUS.md for the precise checks and limitations.
'''

def stage(binary_dir, notices, evidence_path, destination, release_revision=False):
    evidence = json.loads(evidence_path.read_text(encoding='utf-8'))
    required = {'download_stop_new_process_resume', 'upload_to_independent_python_peer',
                'upload_payload_limit_524288', 'upload_payload_limit_1048576',
                'download_payload_limit_524288', 'download_payload_limit_1048576',
                'upload_two_rates_distinguishable', 'download_two_rates_distinguishable'}
    if evidence.get('status') != 'PASS' or {t['name'] for t in evidence['tests']} != required or any(t['status'] != 'PASS' for t in evidence['tests']):
        raise ValueError('All eight independent acceptance cases must pass')
    if evidence['binary_sha256'] != hashlib.sha256((binary_dir / 'flowpeer-cli.exe').read_bytes()).hexdigest():
        raise ValueError('Acceptance evidence is for a different CLI')
    inputs, imports = collect(binary_dir.resolve(), notices.resolve(), [], ("flowpeer.exe", "flowpeer-cli.exe"))
    files = {name: path for name, path in inputs.items() if name in ('flowpeer.exe', 'flowpeer-cli.exe') or name.startswith('THIRD-PARTY-NOTICES/')}
    files['flowpeer.ico'] = ROOT / 'assets/flowpeer.ico'
    files['LOGO.md'] = ROOT / 'assets/FLOWPEER_LOGO.md'
    for path in (ROOT / 'assets/geo').glob('dbip-country-lite.*'):
        files[path.relative_to(ROOT).as_posix()] = path
    files['BUILD_STATUS.md'] = ROOT / 'docs' / ('FLOWPEER_PREVIEW8_1.md' if release_revision else 'FLOWPEER_PREVIEW8_2026-12-10.md')
    files['FLAGS.md'] = ROOT / 'crates/desktop/assets/FLAGS.md'
    files['NATURAL_EARTH.md'] = ROOT / 'crates/desktop/assets/NATURAL_EARTH.md'
    if 'assets/geo/dbip-country-lite.csv' not in files:
        raise ValueError('Bundled GeoIP data is required')
    destination.mkdir(parents=True, exist_ok=False)
    for name, source in files.items():
        safe_name(name)
        if source.is_symlink() or not source.is_file():
            raise ValueError(f'Not a regular stage input: {source}')
        target = destination / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
    public_evidence = {key: evidence[key] for key in ('binary_sha256', 'scope', 'fixture', 'tests', 'status')}
    (destination / 'qualification.json').write_text(json.dumps(public_evidence, indent=2) + '\n', encoding='utf-8')
    readme = README.replace('Preview 8 per Windows', 'Preview 8.1 per Windows') if release_revision else README
    (destination / 'LEGGIMI.txt').write_text(readme, encoding='utf-8-sig')
    inventory = {p.relative_to(destination).as_posix(): {'bytes': p.stat().st_size, 'sha256': hashlib.sha256(p.read_bytes()).hexdigest()} for p in destination.rglob('*') if p.is_file()}
    manifest = {'product': 'flowpeer', 'desktop_executable':'flowpeer.exe', 'cli_executable':'flowpeer-cli.exe', 'version': '0.1.0-preview.8.1' if release_revision else '0.1.0-preview.8', 'build_profile': 'release' if release_revision else 'dev; delivery copies stripped',
                'network_qualification': 'Synthetic V1 localhost only', 'visual_qualification': 'Partial; see BUILD_STATUS.md',
                'pe_imports': imports, 'files': inventory}
    (destination / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n', encoding='utf-8')
    print(json.dumps({'stage': str(destination.resolve()), 'files': len(inventory) + 1, 'bytes': sum(v['bytes'] for v in inventory.values())}))

if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary-dir', type=Path, required=True)
    parser.add_argument('--notices', type=Path, required=True)
    parser.add_argument('--evidence', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--release-revision', action='store_true', help='Stage the release build for Preview 8.1')
    args = parser.parse_args()
    stage(args.binary_dir, args.notices, args.evidence, args.output, args.release_revision)
