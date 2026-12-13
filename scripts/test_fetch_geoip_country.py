"""Offline input-policy checks for the optional whole-country-database fetcher."""
import gzip
import io
from pathlib import Path
import tempfile
import unittest

import fetch_geoip_country as fetch


class FetchInputTests(unittest.TestCase):
    def expand(self, data):
        with tempfile.TemporaryDirectory() as directory:
            return fetch.expand_and_validate(io.BytesIO(gzip.compress(data)), Path(directory) / 'country.csv')

    def test_valid_dual_stack_country_ranges(self):
        data = b'1.0.0.0,1.0.0.255,AU\n2.0.0.0,2.0.0.255,FR\n2001:4860::,2001:4860::ffff,US\n'
        self.assertEqual(self.expand(data), (len(data), 3))

    def test_overlap_or_invalid_data_is_rejected(self):
        for data in [b'1.0.0.0,1.0.0.255,AU\n1.0.0.128,1.0.1.0,AU\n',
                     b'1.0.0.0,::1,AU\n', b'1.0.0.0,1.0.0.255,Australia\n', b'']:
            with self.subTest(data=data), self.assertRaises(ValueError):
                self.expand(data)

    def test_gzip_bomb_does_not_exceed_output_budget(self):
        original = fetch.MAX_EXPANDED
        try:
            fetch.MAX_EXPANDED = 16
            with self.assertRaisesRegex(ValueError, '64 MiB'):
                self.expand(b'1.0.0.0,1.0.0.255,AU\n' * 3)
        finally:
            fetch.MAX_EXPANDED = original


if __name__ == '__main__':
    unittest.main()
