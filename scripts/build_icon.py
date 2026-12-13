"""Encode the original BurstPeer B mark as a multi-size Windows icon."""
from pathlib import Path
import struct
import zlib

def icon_bytes():
    images = []
    for size in (16, 32, 48, 256):
        rows = bytearray()
        for y in range(size):
            rows.append(0)
            for x in range(size):
                sx, sy = x * 32 // size, y * 32 // size
                mark = (8 <= sx < 12 and 6 <= sy < 26) or (11 <= sx < 23 and (6 <= sy < 10 or 14 <= sy < 18 or 22 <= sy < 26)) or (22 <= sx < 26 and (9 <= sy < 15 or 17 <= sy < 23))
                rows.extend((69, 211, 228, 255) if mark else (20, 34, 51, 255))
        def chunk(name, data):
            return struct.pack('>I', len(data)) + name + data + struct.pack('>I', zlib.crc32(name + data))
        png = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', size, size, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(bytes(rows), 9)) + chunk(b'IEND', b'')
        images.append((size, png))
    output = struct.pack('<HHH', 0, 1, len(images))
    offset = 6 + 16 * len(images)
    for size, data in images:
        output += struct.pack('<BBBBHHII', size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    return output + b''.join(data for _, data in images)

if __name__ == '__main__':
    target = Path(__file__).resolve().parents[1] / 'assets/BurstPeer.ico'
    target.write_bytes(icon_bytes())
    print(target)
