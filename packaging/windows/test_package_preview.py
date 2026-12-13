"""Bounded PE import parser and archive-name regression checks; no executable runs."""
import struct
from pathlib import Path
import tempfile
import unittest
from package_preview import PE, safe_name

class PortableInputs(unittest.TestCase):
    def image(self):
        data = bytearray(0x600)
        data[:2] = b'MZ'
        struct.pack_into('<I', data, 0x3c, 0x80)
        data[0x80:0x84] = b'PE\0\0'
        struct.pack_into('<HHIIIHH', data, 0x84, 0x8664, 1, 0, 0, 0, 0xf0, 2)
        struct.pack_into('<H', data, 0x98, 0x20b)
        struct.pack_into('<Q', data, 0x98 + 24, 0x140000000)
        struct.pack_into('<I', data, 0x98 + 60, 0x200)
        struct.pack_into('<I', data, 0x98 + 108, 16)
        struct.pack_into('<II', data, 0x98 + 112 + 8, 0x1000, 40)
        struct.pack_into('<II', data, 0x98 + 112 + 13 * 8, 0x1080, 64)
        struct.pack_into('<IIII', data, 0x188 + 8, 0x400, 0x1000, 0x400, 0x200)
        struct.pack_into('<I', data, 0x200 + 12, 0x1060)
        data[0x260:0x26d] = b'KERNEL32.dll\0'
        struct.pack_into('<II', data, 0x280, 1, 0x10e0)
        data[0x2e0:0x2eb] = b'USER32.dll\0'
        return data

    def parse(self, data):
        with tempfile.TemporaryDirectory(prefix='burstpeer-pe-test-') as directory:
            path = Path(directory) / 'fixture.exe'
            path.write_bytes(data)
            return PE(path).imports()

    def test_normal_and_delay_import_names(self):
        self.assertEqual(self.parse(self.image()), [
            {'name': 'KERNEL32.dll', 'kind': 'import'},
            {'name': 'USER32.dll', 'kind': 'delay_import'}])

    def test_wrong_architecture_and_outside_rva_fail(self):
        image = self.image(); struct.pack_into('<H', image, 0x84, 0x14c)
        with self.assertRaises(ValueError): self.parse(image)
        image = self.image(); struct.pack_into('<I', image, 0x20c, 0xffffffff)
        with self.assertRaises(ValueError): self.parse(image)

    def test_traversal_and_windows_paths_fail(self):
        for name in ('../escape', '/absolute', 'C:/drive', 'a\\b', 'a//b', 'a/../b', 'file. ', 'NUL.txt', 'a/CON', 'bad*name', 'zero\0byte'):
            with self.subTest(name=name), self.assertRaises(ValueError): safe_name(name)
        self.assertEqual(safe_name('THIRD-PARTY-NOTICES/LICENSE.txt'), 'THIRD-PARTY-NOTICES/LICENSE.txt')

if __name__ == '__main__': unittest.main()
