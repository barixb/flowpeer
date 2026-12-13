"""Independent localhost HTTP tracker + BEP 9 metadata peer qualification.

Only the existing synthetic 8 MiB V1 fixture is served. No public swarm is used.
"""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import socket
import struct
import subprocess
import sys
import threading
from urllib.parse import unquote_to_bytes

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'research/backend-qualification/scripts'))
import wire_peer as wire

def encode(value):
    if isinstance(value, bytes):
        return str(len(value)).encode() + b':' + value
    if isinstance(value, int):
        return b'i' + str(value).encode() + b'e'
    if isinstance(value, list):
        return b'l' + b''.join(map(encode, value)) + b'e'
    if isinstance(value, dict):
        return b'd' + b''.join(encode(k) + encode(value[k]) for k in sorted(value)) + b'e'
    raise TypeError(type(value))

def decode(data, offset=0):
    start = data[offset:offset + 1]
    if start == b'i':
        end = data.index(b'e', offset)
        return int(data[offset + 1:end]), end + 1
    if start in (b'd', b'l'):
        result = {} if start == b'd' else []
        offset += 1
        while data[offset:offset + 1] != b'e':
            value, offset = decode(data, offset)
            if start == b'd':
                result[value], offset = decode(data, offset)
            else:
                result.append(value)
        return result, offset + 1
    colon = data.index(b':', offset)
    end = colon + 1 + int(data[offset:colon])
    return data[colon + 1:end], end

class MetadataSeed(wire.SeedPeer):
    def __init__(self):
        self.info = encode(decode((wire.FIXTURES / 'v1.torrent').read_bytes())[0][b'info'])
        assert hashlib.sha1(self.info).digest() == wire.INFO_HASH
        self.metadata_requests = 0
        super().__init__()

    def _serve(self, connection):
        try:
            connection.settimeout(15)
            connection.sendall(b'\x13BitTorrent protocol' + b'\x00\x00\x00\x00\x00\x10\x00\x00' + wire.INFO_HASH + wire.PEER_ID)
            response = wire.read_exact(connection, 68)
            if response[28:48] != wire.INFO_HASH:
                raise ValueError('Wrong fixture infohash')
            wire.send_message(connection, 20, b'\x00' + encode({b'm': {b'ut_metadata': 1}, b'metadata_size': len(self.info)}))
            wire.send_message(connection, 5, bytes([255]) * (wire.META['piece_count'] // 8))
            wire.send_message(connection, 1)
            metadata_id = None
            while not self.closed.is_set():
                kind, body = wire.receive_message(connection)
                if kind == 20 and body:
                    message, _ = decode(body[1:])
                    if body[0] == 0:
                        metadata_id = message.get(b'm', {}).get(b'ut_metadata')
                    elif body[0] == 1 and message.get(b'msg_type') == 0:
                        piece = message[b'piece']
                        block = self.info[piece * 16384:(piece + 1) * 16384]
                        if not block or not metadata_id:
                            raise ValueError('Invalid metadata request')
                        header = encode({b'msg_type': 1, b'piece': piece, b'total_size': len(self.info)})
                        wire.send_message(connection, 20, bytes([metadata_id]) + header + block)
                        with self.lock:
                            self.metadata_requests += 1
                elif kind == 6:
                    index, offset, length = struct.unpack('>III', body)
                    start = index * wire.PIECE + offset
                    if not (0 < length <= wire.BLOCK and offset + length <= wire.PIECE and start + length <= wire.SIZE):
                        raise ValueError('Request outside synthetic fixture')
                    wire.send_message(connection, 7, body[:8] + self.payload[start:start + length])
                    with self.lock:
                        self.sent_payload += length
        except (EOFError, ConnectionError, OSError):
            pass
        except Exception as error:
            with self.lock:
                self.errors.append(str(error))
        finally:
            connection.close()

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    binary, output = args.binary.resolve(), args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    peer = MetadataSeed()
    announces = []
    class Tracker(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass
        def do_GET(self):
            fields = dict(part.split('=', 1) for part in self.path.partition('?')[2].split('&') if '=' in part)
            if unquote_to_bytes(fields.get('info_hash', '')) != wire.INFO_HASH:
                self.send_error(400)
                return
            announces.append(fields.get('event', 'periodic'))
            data = encode({b'interval': 5, b'complete': 1, b'incomplete': 0,
                           b'peers': socket.inet_aton(peer.endpoint[0]) + struct.pack('>H', peer.endpoint[1])})
            self.send_response(200)
            self.send_header('Content-Length', str(len(data)))
            self.end_headers()
            self.wfile.write(data)
    tracker = ThreadingHTTPServer(('127.0.0.1', 0), Tracker)
    tracker_thread = threading.Thread(target=tracker.serve_forever, daemon=True)
    tracker_thread.start()
    url = f'http://127.0.0.1:{tracker.server_port}/announce'
    report = {'binary_sha256': hashlib.sha256(binary.read_bytes()).hexdigest(),
              'scope': 'Independent synthetic V1 localhost HTTP tracker and BEP 9 metadata retrieval; DHT/LSD disabled', 'tests': []}
    sequence = 0
    def cli(profile, *commands, isolated=False):
        nonlocal sequence
        sequence += 1
        argv = [str(binary), '--profile', str(profile)] + (['--isolated'] if isolated else []) + list(map(str, commands))
        result = subprocess.run(argv, capture_output=True, text=True, encoding='utf-8', timeout=45,
                                creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0))
        (output / f'{sequence:03d}-{commands[0]}.log').write_text(result.stdout + result.stderr, encoding='utf-8')
        if result.returncode:
            raise RuntimeError(f'{commands[0]}: {result.returncode}: {result.stderr}')
        return result.stdout
    try:
        for magnet in (False, True):
            profile = output / ('magnet' if magnet else 'torrent') / 'profile'
            payload = profile.parent / 'payload'
            payload.mkdir(parents=True)
            with socket.socket() as available:
                available.bind(('127.0.0.1', 0))
                port = available.getsockname()[1]
            cli(profile, 'set', 'network.listen_port', port, isolated=True)
            cli(profile, 'set', 'network.dht', 'false', isolated=True)
            cli(profile, 'set', 'storage.download_directory', payload, isolated=True)
            before_announces, before_metadata = len(announces), peer.metadata_requests
            if magnet:
                source = f'magnet:?xt=urn:btih:{wire.INFO_HASH.hex()}&tr={url}'
                result = cli(profile, 'magnet', source)
                tid = result.split('Recorded magnet: ')[1].split()[0]
            else:
                metainfo = decode((wire.FIXTURES / 'v1.torrent').read_bytes())[0]
                metainfo[b'announce'] = url.encode()
                source = output / 'tracker.torrent'
                source.write_bytes(encode(metainfo))
                tid = cli(profile, 'add', source).strip().split()[-1]
            cli(profile, 'start', tid)
            cli(profile, 'run', 8)
            cli(profile, 'stop', tid)
            digest = hashlib.sha256((payload / 'payload.bin').read_bytes()).hexdigest()
            assert digest == wire.META['payload_sha256']
            assert len(announces) > before_announces
            if magnet:
                assert peer.metadata_requests > before_metadata
            assert not peer.errors, peer.errors
            report['tests'].append({'name': 'magnet_tracker_metadata_and_payload' if magnet else 'http_tracker_discovers_seed_and_downloads',
                                    'status': 'PASS', 'payload_sha256': digest, 'announces': len(announces) - before_announces,
                                    'metadata_requests': peer.metadata_requests - before_metadata})
        report['status'] = 'PASS'
    except Exception as error:
        report['status'] = 'FAIL'
        report['error'] = f'{type(error).__name__}: {error}'
    finally:
        tracker.shutdown()
        tracker.server_close()
        tracker_thread.join(timeout=2)
        peer.close()
        (output / 'report.json').write_text(json.dumps(report, indent=2) + '\n', encoding='utf-8')
    print(json.dumps(report, indent=2))
    return 0 if report['status'] == 'PASS' else 1

if __name__ == '__main__':
    raise SystemExit(main())
