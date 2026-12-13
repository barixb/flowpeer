"""Independent, standard-library-only BitTorrent V1 fixture peer.

This intentionally small peer exercises the wire protocol, not an engine API.
It accepts only the fixed local fixture and IPv4 loopback. It is not a client
for arbitrary user torrents. No tracker, discovery, GUI or qBittorrent is used.
"""
import hashlib
import json
from pathlib import Path
import socket
import struct
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "fixtures"
META = json.loads((FIXTURES / "fixture.json").read_text(encoding="utf-8"))
INFO_HASH = bytes.fromhex(META["info_sha1"])
PEER_ID = b"-BPWIRE-000000000010"
assert len(PEER_ID) == 20
BLOCK = 16_384
PIECE = META["piece_length"]
SIZE = META["bytes"]


def read_exact(connection, length):
    result = bytearray()
    while len(result) < length:
        chunk = connection.recv(length - len(result))
        if not chunk:
            raise EOFError("peer closed connection")
        result.extend(chunk)
    return bytes(result)


def handshake(connection):
    connection.sendall(b"\x13BitTorrent protocol" + bytes(8) + INFO_HASH + PEER_ID)
    response = read_exact(connection, 68)
    if response[:20] != b"\x13BitTorrent protocol" or response[28:48] != INFO_HASH:
        raise ValueError("unexpected handshake/infohash")


def send_message(connection, message_id, body=b""):
    connection.sendall(struct.pack(">IB", len(body) + 1, message_id) + body)


def receive_message(connection):
    size = struct.unpack(">I", read_exact(connection, 4))[0]
    if size == 0:
        return None, b""
    if size > 1_048_576:
        raise ValueError("oversized peer message")
    message = read_exact(connection, size)
    return message[0], message[1:]


class SeedPeer:
    def __init__(self):
        self.payload = (FIXTURES / "payload.bin").read_bytes()
        assert hashlib.sha256(self.payload).hexdigest() == META["payload_sha256"]
        self.listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.listener.bind(("127.0.0.1", 0))
        self.listener.listen(8)
        self.listener.settimeout(0.25)
        self.endpoint = self.listener.getsockname()
        self.closed = threading.Event()
        self.lock = threading.Lock()
        self.sent_payload = 0
        self.connections = []
        self.errors = []
        self.thread = threading.Thread(target=self._accept, daemon=True)
        self.thread.start()

    def _accept(self):
        while not self.closed.is_set():
            try:
                connection, _ = self.listener.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            self.connections.append(connection)
            threading.Thread(target=self._serve, args=(connection,), daemon=True).start()

    def _serve(self, connection):
        try:
            connection.settimeout(15)
            handshake(connection)
            # The fixed fixture has exactly 128 pieces, so every bit is valid.
            send_message(connection, 5, bytes([255]) * (META["piece_count"] // 8))
            send_message(connection, 1)
            while not self.closed.is_set():
                kind, body = receive_message(connection)
                if kind != 6:
                    continue
                if len(body) != 12:
                    raise ValueError("invalid request body")
                index, offset, length = struct.unpack(">III", body)
                start = index * PIECE + offset
                if not (0 < length <= BLOCK and offset + length <= PIECE and start + length <= SIZE):
                    raise ValueError("request outside fixture")
                send_message(connection, 7, body[:8] + self.payload[start:start + length])
                with self.lock:
                    self.sent_payload += length
        except (EOFError, ConnectionError, OSError):
            pass
        except Exception as error:
            with self.lock:
                self.errors.append(str(error))
        finally:
            connection.close()

    def close(self):
        self.closed.set()
        self.listener.close()
        for connection in self.connections:
            try:
                connection.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            connection.close()
        self.thread.join(timeout=2)


def download(endpoint, output, duration=None):
    """Receive/validate each block; optional sustained repeated requests for rate.

    Rate observations count only payload in complete PIECE messages received by
    this independent peer. They exclude handshake/request/header overhead.
    """
    host, port = endpoint.rsplit(":", 1)
    if host != "127.0.0.1":
        raise ValueError("only fixture loopback endpoints are accepted")
    payload = (FIXTURES / "payload.bin").read_bytes()
    data = bytearray(SIZE)
    received = set()
    pending = set()
    total_payload = 0
    started = time.monotonic()
    last_sample = started
    samples = [{"elapsed_s": 0.0, "payload_bytes": 0}]
    blocks = [(index, offset, BLOCK) for index in range(META["piece_count"])
              for offset in range(0, PIECE, BLOCK)]
    cursor = 0
    choked = True
    with socket.create_connection((host, int(port)), timeout=10) as connection:
        connection.settimeout(30)
        handshake(connection)
        send_message(connection, 2)
        while duration is not None or len(received) < len(blocks):
            if not choked:
                while len(pending) < 16:
                    if duration is None and cursor == len(blocks):
                        break
                    block = blocks[cursor % len(blocks)]
                    cursor += 1
                    pending.add(block[:2])
                    send_message(connection, 6, struct.pack(">III", *block))
            kind, body = receive_message(connection)
            if kind == 0:
                choked = True
            elif kind == 1:
                choked = False
            elif kind == 7:
                if len(body) < 8:
                    raise ValueError("invalid piece body")
                index, offset = struct.unpack(">II", body[:8])
                block = body[8:]
                if (index, offset) not in pending:
                    raise ValueError("unsolicited block")
                pending.remove((index, offset))
                start = index * PIECE + offset
                if block != payload[start:start + len(block)]:
                    raise ValueError("payload differs from independent fixture")
                data[start:start + len(block)] = block
                received.add((index, offset))
                total_payload += len(block)
            now = time.monotonic()
            if now - last_sample >= 1:
                samples.append({"elapsed_s": now - started, "payload_bytes": total_payload})
                last_sample = now
            if duration is not None and now - started >= duration:
                break
    elapsed = time.monotonic() - started
    samples.append({"elapsed_s": elapsed, "payload_bytes": total_payload})
    complete = len(received) == len(blocks)
    digest = hashlib.sha256(data).hexdigest() if complete else None
    if complete:
        if digest != META["payload_sha256"]:
            raise ValueError("final SHA-256 mismatch")
        for index in range(META["piece_count"]):
            if hashlib.sha1(data[index * PIECE:(index + 1) * PIECE]).hexdigest() != META["piece_sha1"][index]:
                raise ValueError("piece SHA-1 mismatch")
        Path(output).write_bytes(data)
    return {"payload_bytes": total_payload, "elapsed_s": elapsed,
            "complete": complete, "sha256": digest, "samples": samples}
