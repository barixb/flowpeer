"""Application/CLI acceptance with the project's independent stdlib V1 peer.

Provenance: imports research/backend-qualification/scripts/wire_peer.py, original
project fixture protocol implementation; does not embed third-party engine code.
Every application process receives its own generated profile and --isolated.
"""
import argparse
import hashlib
import json
from pathlib import Path
import queue
import shutil
import socket
import subprocess
import sys
import threading
import time

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'research/backend-qualification/scripts'))
from wire_peer import FIXTURES, META, SeedPeer, download

FLAGS = getattr(subprocess, 'CREATE_NO_WINDOW', 0)

class Harness:
    def __init__(self, binary, output):
        self.binary, self.output = binary.resolve(), output.resolve()
        self.output.mkdir(parents=True, exist_ok=False)
        self.processes = []
        self.counter = 0
        self.report = {'scope': 'Actual BurstPeer CLI/Application against independent Python wire peer; loopback only',
                       'binary': str(self.binary), 'binary_sha256': hashlib.sha256(self.binary.read_bytes()).hexdigest(),
                       'fixture': META, 'independent_peer_source_sha256': hashlib.sha256((ROOT / 'research/backend-qualification/scripts/wire_peer.py').read_bytes()).hexdigest(),
                       'tests': [], 'commands': []}

    def spawn(self, profile, *args):
        self.counter += 1
        argv = [str(self.binary), '--profile', str(profile), '--isolated', *map(str, args)]
        log = self.output / f'{self.counter:03d}-{args[0]}.log'
        p = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             text=True, encoding='utf-8', creationflags=FLAGS)
        self.processes.append(p)
        lines, values = queue.Queue(), []
        def collect():
            with log.open('w', encoding='utf-8') as f:
                for line in p.stdout:
                    f.write(line); f.flush()
                    try:
                        value = json.loads(line)
                        values.append({'elapsed_s': time.monotonic() - started, 'snapshot': value})
                        lines.put(value)
                    except json.JSONDecodeError:
                        pass
        started = time.monotonic()
        thread = threading.Thread(target=collect, daemon=True); thread.start()
        self.report['commands'].append({'pid': p.pid, 'argv': argv, 'log': log.name})
        return p, lines, values, thread, log

    def cli(self, profile, *args, timeout=30):
        p, _, values, thread, log = self.spawn(profile, *args)
        p.wait(timeout=timeout); thread.join(timeout=2)
        if p.returncode:
            raise RuntimeError(f'{args[0]} exited {p.returncode}: {log.read_text(encoding="utf-8")}')
        return log.read_text(encoding='utf-8'), values

    def prepare(self, name, rate=None, seed=False):
        profile = self.output / name / 'profile'
        payload = self.output / name / 'payload'
        payload.mkdir(parents=True)
        if seed:
            shutil.copyfile(FIXTURES / 'payload.bin', payload / 'payload.bin')
        self.cli(profile, 'set', 'storage.download_directory', payload)
        if rate:
            direction, amount = rate
            self.cli(profile, 'set', f'transfer.{direction}_bps', amount)
            self.cli(profile, 'set', f'transfer.{direction}_mode', 'limited')
        text, _ = self.cli(profile, 'add', FIXTURES / 'v1.torrent')
        torrent_id = text.strip().split()[-1]
        if len(torrent_id) != 32:
            raise ValueError(f'Cannot parse imported torrent id: {text}')
        return profile, payload, torrent_id

    def complete_download_restart(self):
        peer = SeedPeer()
        try:
            profile, payload, tid = self.prepare('restart', ('download', 524288))
            self.cli(profile, 'add-peer', tid, f'{peer.endpoint[0]}:{peer.endpoint[1]}')
            self.cli(profile, 'start', tid)
            assert peer.sent_payload == 0, 'One-shot start consumed payload before run'
            _, before = self.cli(profile, 'run', 4)
            partial = before[-1]['snapshot']['torrents'][0]['verified_bytes']
            assert 0 < partial < META['bytes'], f'Not partial: {partial}'
            self.cli(profile, 'stop', tid)
            _, stopped = self.cli(profile, 'list')
            assert stopped[0]['snapshot']['torrents'][0]['lifecycle'] == 'Stopped'
            # A fresh inspection process does not start/recheck a stopped torrent.
            # Independently hash durable pieces instead of assuming it retained
            # the previous process's in-memory verification counters.
            checkpoint = 0
            with (payload / 'payload.bin').open('rb') as file:
                for expected in META['piece_sha1']:
                    piece = file.read(META['piece_length'])
                    if hashlib.sha1(piece).hexdigest() == expected:
                        checkpoint += len(piece)
            assert checkpoint >= partial, (partial, checkpoint)
            sent_at_stop = peer.sent_payload
            time.sleep(.3)
            assert peer.sent_payload == sent_at_stop, 'Stopped application still transfers'
            self.cli(profile, 'set', 'transfer.download_mode', 'unlimited')
            self.cli(profile, 'start', tid)
            assert peer.sent_payload == sent_at_stop, 'One-shot restart consumed payload before run'
            _, after = self.cli(profile, 'run', 8)
            restored = after[0]['snapshot']['torrents'][0]['verified_bytes']
            final = after[-1]['snapshot']['torrents'][0]
            assert final['verified_bytes'] == META['bytes'], final
            # Recheck is asynchronous; an initial zero is not evidence that the
            # saved pieces were lost. Observe the actual remaining wire bytes.
            resumed_wire = peer.sent_payload - sent_at_stop
            remaining = META['bytes'] - checkpoint
            assert resumed_wire <= remaining + 2 * META['piece_length'], (resumed_wire, remaining)
            digest = hashlib.sha256((payload / 'payload.bin').read_bytes()).hexdigest()
            assert digest == META['payload_sha256']
            assert not peer.errors, peer.errors
            self.report['tests'].append({'name': 'download_stop_new_process_resume', 'status': 'PASS',
                'partial_verified_bytes': partial, 'stopped_verified_bytes': checkpoint,
                'new_process_verified_bytes': restored, 'final_sha256': digest,
                'resumed_wire_bytes': resumed_wire, 'remaining_bytes_at_checkpoint': remaining,
                'independent_seed_payload_bytes': peer.sent_payload,
                'recovery': 'full recheck of partial files; no claim of native fastresume'})
        finally:
            peer.close()

    def upload(self, rate=None):
        name = f'upload-{rate or "unlimited"}'
        profile, _, tid = self.prepare(name, ('upload', rate) if rate else None, True)
        self.cli(profile, 'start', tid)
        p, lines, values, thread, _ = self.spawn(profile, 'run', 15)
        deadline = time.monotonic() + 10
        ready = None
        while time.monotonic() < deadline:
            try:
                snapshot = lines.get(timeout=min(2, max(.01, deadline - time.monotonic())))
            except queue.Empty:
                continue
            if snapshot['torrents'][0]['verified_bytes'] == META['bytes']:
                ready = snapshot; break
        assert ready is not None, 'Seed failed to verify fixture'
        observed = download(ready['listen_addr'], self.output / f'{name}-received.bin', 8 if rate else None)
        if rate:
            result = rate_result('upload', rate, observed['samples'])
        else:
            assert observed['complete'] and observed['sha256'] == META['payload_sha256']
            result = {'name': 'upload_to_independent_python_peer', 'status': 'PASS', **observed}
        self.report['tests'].append(result)
        p.terminate(); p.wait(timeout=10); thread.join(timeout=2)

    def download_rate(self, rate):
        peer = SeedPeer()
        try:
            profile, _, tid = self.prepare(f'download-{rate}', ('download', rate))
            self.cli(profile, 'add-peer', tid, f'{peer.endpoint[0]}:{peer.endpoint[1]}')
            self.cli(profile, 'start', tid)
            _, values = self.cli(profile, 'run', 7)
            samples = [{'elapsed_s': v['elapsed_s'], 'payload_bytes': v['snapshot']['torrents'][0]['downloaded_bytes']} for v in values]
            result = rate_result('download', rate, samples)
            result['independent_seed_payload_bytes'] = peer.sent_payload
            result['observation'] = 'Application engine payload-received counter; seed transmit count separately includes socket/read-ahead pipeline'
            self.report['tests'].append(result)
        finally:
            peer.close()

    def cleanup(self):
        for p in self.processes:
            if p.poll() is None:
                p.terminate()
                try: p.wait(timeout=10)
                except subprocess.TimeoutExpired: p.kill(); p.wait(timeout=5)


def rate_result(direction, rate, samples):
    # Exclude first two seconds: librqbit starts with a one-second token bucket.
    start = next(s for s in samples if s['elapsed_s'] >= 2)
    end = samples[-1]
    elapsed = end['elapsed_s'] - start['elapsed_s']
    payload = end['payload_bytes'] - start['payload_bytes']
    bps = payload / elapsed
    # One bucket + 16 outstanding 16KiB blocks are allowed at a window boundary.
    allowance = rate + 16 * 16384
    ceiling = rate * elapsed + allowance
    status = 'PASS' if elapsed >= 3 and payload > 0 and payload <= ceiling * 1.05 and bps >= rate * .65 else 'FAIL'
    return {'name': f'{direction}_payload_limit_{rate}', 'status': status, 'limit_bps': rate,
            'window_seconds': elapsed, 'window_payload_bytes': payload, 'observed_bps': bps,
            'ceiling_bytes': ceiling, 'boundary_allowance_bytes': allowance,
            'measurement': 'payload bytes only; handshake, headers and requests excluded',
            'samples': samples}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--only', choices=('restart',), help='Run only restart recovery; report is explicitly scoped to that case')
    args = parser.parse_args()
    h = Harness(args.binary, args.output)
    h.report['suite'] = 'restart-only' if args.only else 'full'
    try:
        h.cli(h.output / 'help-unused-profile', '--help')
        with socket.socket() as listener:
            listener.bind(('127.0.0.1', 0)); listener.listen(1)
            listener.settimeout(2)
            with socket.create_connection(listener.getsockname(), timeout=2) as client:
                connection, _ = listener.accept()
                with connection:
                    connection.settimeout(2)
                    client.sendall(b'BurstPeer probe')
                    assert connection.recv(15) == b'BurstPeer probe'
                    connection.sendall(b'ack')
                    assert client.recv(3) == b'ack'
        h.report['loopback_probe'] = 'PASS'
        cases = [h.complete_download_restart, h.upload,
                 lambda: h.upload(524288), lambda: h.upload(1048576),
                 lambda: h.download_rate(524288), lambda: h.download_rate(1048576)]
        if args.only == 'restart':
            cases = [h.complete_download_restart]
        for case in cases:
            try:
                case()
                print(json.dumps(h.report['tests'][-1]), flush=True)
            except Exception as error:
                result = {'name': getattr(case, '__name__', 'case'), 'status': 'FAIL',
                          'error': f'{type(error).__name__}: {error}'}
                if isinstance(error, PermissionError) or getattr(error, 'winerror', None) == 10013:
                    result['status'] = 'BLOCKED'
                h.report['tests'].append(result); print(json.dumps(result), flush=True)
                h.cleanup()
                if result['status'] == 'BLOCKED':
                    break
    except KeyboardInterrupt:
        h.report['tests'].append({'name': 'interrupted_acceptance', 'status': 'BLOCKED', 'error': 'User interrupted the run; qualification is incomplete'})
    except (PermissionError, OSError) as error:
        h.report['tests'].append({'name': 'network_process_readiness', 'status': 'BLOCKED' if isinstance(error, PermissionError) or getattr(error, 'winerror', None) == 10013 else 'FAIL', 'error': str(error)})
    except Exception as error:
        h.report['tests'].append({'name': 'harness_readiness', 'status': 'FAIL', 'error': f'{type(error).__name__}: {error}'})
    finally:
        h.cleanup()
        rates = [r for r in h.report['tests'] if 'observed_bps' in r]
        for direction in ('upload', 'download'):
            pair = sorted((r for r in rates if r['name'].startswith(direction)), key=lambda r: r['limit_bps'])
            if len(pair) == 2:
                ratio = pair[1]['observed_bps'] / max(1, pair[0]['observed_bps'])
                h.report['tests'].append({'name': f'{direction}_two_rates_distinguishable',
                    'status': 'PASS' if 1.4 <= ratio <= 2.8 else 'FAIL', 'higher_to_lower_ratio': ratio})
        statuses = [t['status'] for t in h.report['tests']]
        required = {'download_stop_new_process_resume', 'upload_to_independent_python_peer',
                    'upload_payload_limit_524288', 'upload_payload_limit_1048576',
                    'download_payload_limit_524288', 'download_payload_limit_1048576',
                    'upload_two_rates_distinguishable', 'download_two_rates_distinguishable'}
        if args.only == 'restart':
            required = {'download_stop_new_process_resume'}
        if not any(s in ('FAIL', 'BLOCKED') for s in statuses) and not required.issubset({t['name'] for t in h.report['tests']}):
            h.report['tests'].append({'name': 'incomplete_acceptance', 'status': 'FAIL', 'error': 'Required cases did not all produce evidence'})
            statuses.append('FAIL')
        h.report['status'] = 'FAIL' if 'FAIL' in statuses else ('BLOCKED' if 'BLOCKED' in statuses else 'PASS')
        (h.output / 'report.json').write_text(json.dumps(h.report, indent=2) + '\n', encoding='utf-8')
    return {'PASS': 0, 'FAIL': 1, 'BLOCKED': 2}[h.report['status']]

if __name__ == '__main__':
    raise SystemExit(main())
