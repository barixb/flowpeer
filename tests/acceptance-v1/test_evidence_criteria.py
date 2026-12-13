"""Offline checks for rate-evidence criteria (no network or engine substitute)."""
import unittest
from run_acceptance import rate_result

class RateEvidenceCriteria(unittest.TestCase):
    def samples(self, rate):
        return [{'elapsed_s': t, 'payload_bytes': int(t * rate)} for t in (0, 1, 2, 3, 4, 5, 6)]

    def test_sustained_limited_payload_is_accepted(self):
        for rate in (524288, 1048576):
            self.assertEqual(rate_result('upload', rate, self.samples(rate))['status'], 'PASS')

    def test_unlimited_transfer_cannot_pass_ceiling(self):
        self.assertEqual(rate_result('upload', 524288, self.samples(4 * 524288))['status'], 'FAIL')

    def test_stalled_and_too_short_windows_cannot_pass(self):
        self.assertEqual(rate_result('download', 524288, self.samples(0))['status'], 'FAIL')
        self.assertEqual(rate_result('download', 524288, self.samples(524288)[:4])['status'], 'FAIL')

if __name__ == '__main__':
    unittest.main()
