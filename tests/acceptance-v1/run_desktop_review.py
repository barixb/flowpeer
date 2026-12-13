"""Exercise the real desktop bridge against an independent localhost BEP 9 peer.

No desktop window, public swarm, or user profile is used.
"""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import threading
import time
from urllib.parse import unquote_to_bytes
from run_discovery import MetadataSeed, encode, wire


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--test-binary', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    root = args.output.resolve()
    root.mkdir(parents=True, exist_ok=False)
    peer = MetadataSeed()
    announces = []

    class Tracker(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            fields = dict(p.split('=', 1) for p in self.path.partition('?')[2].split('&') if '=' in p)
            if unquote_to_bytes(fields.get('info_hash', '')) != wire.INFO_HASH:
                self.send_error(400)
                return
            announces.append(fields.get('event', 'periodic'))
            body = encode({b'interval': 3600, b'complete': 1, b'incomplete': 0,
                           b'peers': socket.inet_aton(peer.endpoint[0]) + struct.pack('>H', peer.endpoint[1])})
            self.send_response(200)
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    tracker = ThreadingHTTPServer(('127.0.0.1', 0), Tracker)
    threading.Thread(target=tracker.serve_forever, daemon=True).start()
    magnet = f'magnet:?xt=urn:btih:{wire.INFO_HASH.hex()}&tr=http://127.0.0.1:{tracker.server_port}/announce'
    env = dict(os.environ, BURSTPEER_DESKTOP_TEST_ROOT=str(root), BURSTPEER_DESKTOP_TEST_MAGNET=magnet)
    report = {'test_binary_sha256': hashlib.sha256(args.test_binary.read_bytes()).hexdigest(),
              'scope': 'Real desktop bridge, synthetic 8 MiB V1 fixture, localhost only', 'tests': []}
    process = None
    try:
        with (root / 'desktop-bridge.log').open('w', encoding='utf-8') as log:
            process = subprocess.Popen([str(args.test_binary.resolve()), '--ignored', '--exact',
                                        'bridge::tests::independent_magnet_preview_import_and_reannounce', '--nocapture'],
                                       env=env, stdout=log, stderr=subprocess.STDOUT,
                                       creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))

            def wait(predicate, label):
                deadline = time.monotonic() + 30
                while not predicate():
                    if process.poll() is not None or time.monotonic() > deadline:
                        raise RuntimeError(f'{label}: bridge exited or timed out')
                    time.sleep(.025)

            wait(lambda: (root / 'preview-ready').exists(), 'metadata preview')
            assert peer.metadata_requests > 0
            assert peer.sent_payload == 0, 'Preview must not request payload'
            assert not (root / 'payload/payload.bin').exists()
            report['tests'].append({'name': 'magnet_preview_metadata_only', 'status': 'PASS',
                                    'metadata_requests': peer.metadata_requests, 'payload_bytes': peer.sent_payload})
            (root / 'allow-import').touch()
            wait(lambda: (root / 'download-complete').exists(), 'reviewed import')
            assert (root / 'desktop-stop-start').exists()
            report['tests'].append({'name': 'desktop_stop_start_during_transfer', 'status': 'PASS', 'detail': (root / 'desktop-stop-start').read_text()})
            digest = hashlib.sha256((root / 'payload/payload.bin').read_bytes()).hexdigest()
            assert digest == wire.META['payload_sha256']
            report['tests'].append({'name': 'reviewed_magnet_download_integrity', 'status': 'PASS', 'sha256': digest})
            baseline = len(announces)
            (root / 'allow-reannounce').touch()
            wait(lambda: (root / 'reannounce-requested').exists() and len(announces) > baseline, 'tracker reannounce')
            report['tests'].append({'name': 'immediate_tracker_reannounce', 'status': 'PASS',
                                    'interval_seconds': 3600, 'announces_before': baseline, 'announces_after': len(announces)})
            (root / 'reannounce-observed').touch()
            assert process.wait(timeout=20) == 0
            report['tests'].append({'name': 'desktop_restart_stop_recheck', 'status': 'PASS'})
            assert not peer.errors, peer.errors
        report['status'] = 'PASS'
    except Exception as error:
        report['status'] = 'FAIL'
        report['error'] = str(error)
        raise
    finally:
        if process and process.poll() is None:
            process.terminate()
            process.wait(timeout=10)
        peer.close()
        tracker.shutdown()
        tracker.server_close()
        (root / 'report.json').write_text(json.dumps(report, indent=2) + '\n', encoding='utf-8')
        print(json.dumps(report))


if __name__ == '__main__':
    main()
