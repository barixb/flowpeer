"""Independent Python/hashlib BEP52 fixtures for Rust metadata tests.

No qBittorrent implementation is used. Deterministic generated payloads are ours.
Run with Python 3; writes only the adjacent fixtures directory.
"""
from __future__ import annotations

import hashlib
import json
from pathlib import Path

BLOCK = 16_384
PIECE = 32_768
HERE = Path(__file__).resolve().parent


def encode(value):
    if isinstance(value, int):
        return b"i" + str(value).encode("ascii") + b"e"
    if isinstance(value, bytes):
        return str(len(value)).encode("ascii") + b":" + value
    if isinstance(value, list):
        return b"l" + b"".join(map(encode, value)) + b"e"
    if isinstance(value, dict):
        return b"d" + b"".join(encode(k) + encode(value[k]) for k in sorted(value)) + b"e"
    raise TypeError(type(value))


def parent(a, b):
    return hashlib.sha256(a + b).digest()


def roots(data):
    if not data:
        return None, []
    leaves = [hashlib.sha256(data[i:i + BLOCK]).digest() for i in range(0, len(data), BLOCK)]
    leaves += [bytes(32)] * ((1 << (len(leaves) - 1).bit_length()) - len(leaves))
    layers = [leaves]
    while len(layers[-1]) > 1:
        current = layers[-1]
        layers.append([parent(current[i], current[i + 1]) for i in range(0, len(current), 2)])
    pieces = layers[1][: (len(data) + PIECE - 1) // PIECE] if len(data) > PIECE else []
    return layers[-1][0], pieces


def generate():
    destination = HERE / "fixtures"
    destination.mkdir(exist_ok=True)
    payloads = {
        b"a.bin": bytes((i * 13 + 19) % 256 for i in range(3_001)),
        b"b.bin": bytes((i * 7 + 11) % 256 for i in range(65_537)),
        b"empty.txt": b"",
    }
    file_tree = {}
    piece_layers = {}
    files_v1 = []
    concatenated = bytearray()
    for index, (name, data) in enumerate(payloads.items()):
        (destination / name.decode("ascii")).write_bytes(data)
        root, layer = roots(data)
        props = {b"length": len(data)}
        if root is not None:
            props[b"pieces root"] = root
        file_tree[name] = {b"": props}
        if layer:
            piece_layers[root] = b"".join(layer)
        files_v1.append({b"length": len(data), b"path": [name]})
        concatenated.extend(data)
        if index < len(payloads) - 1 and len(data) % PIECE:
            padding = PIECE - len(data) % PIECE
            files_v1.append({b"attr": b"p", b"length": padding, b"path": [b".pad", str(padding).encode("ascii")]})
            concatenated.extend(bytes(padding))
    info_v2 = {b"file tree": file_tree, b"meta version": 2, b"name": b"independent", b"piece length": PIECE}
    info_hybrid = dict(info_v2)
    info_hybrid.update({b"files": files_v1, b"pieces": b"".join(hashlib.sha1(concatenated[i:i + PIECE]).digest() for i in range(0, len(concatenated), PIECE))})
    summary = {}
    for label, info in [("v2", info_v2), ("hybrid", info_hybrid)]:
        torrent = encode({b"info": info, b"piece layers": piece_layers})
        (destination / f"independent-{label}.torrent").write_bytes(torrent)
        summary[label] = {"info_sha1": hashlib.sha1(encode(info)).hexdigest(), "info_sha256": hashlib.sha256(encode(info)).hexdigest(), "torrent_sha256": hashlib.sha256(torrent).hexdigest()}
    summary["files"] = {name.decode("ascii"): {"length": len(data), "sha256": hashlib.sha256(data).hexdigest(), "merkle_root": roots(data)[0].hex() if data else None} for name, data in payloads.items()}
    summary["hash_boundaries"] = {str(n): {"sha1": hashlib.sha1(bytes(range(n))).hexdigest(), "sha256": hashlib.sha256(bytes(range(n))).hexdigest()} for n in [55, 56, 63, 64, 65]}
    (destination / "expected.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    generate()
