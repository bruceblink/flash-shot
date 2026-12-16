"""Fail-closed evidence verification tests; no live device or pipe required."""
import importlib.util
from pathlib import Path
import struct
import unittest

SPEC = importlib.util.spec_from_file_location(
    "verify_pipe", Path(__file__).with_name("s2b-named-pipe-stop-drain-verify.py"))
verify = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(verify)


class NamedPipeStopDrainTests(unittest.TestCase):
    def test_deterministic_pcm(self):
        pcm = verify.expected_pcm()
        self.assertEqual(len(pcm), 393600)
        self.assertEqual(struct.unpack("<2h", pcm[:4]), (-16320, -15328))

    def test_receipt_rejects_incomplete_counts_and_inconsistent_phases(self):
        receipt = dict(packets=410, frames=196800, bytes=393600, connected_ms=5,
                       writer_closed_ms=4100, q_sent_ms=4100, exit_ms=4200,
                       child_exited=True, pipe_closed=True)
        verify.validate_receipt(receipt, True)
        verify.validate_receipt({**receipt, "q_sent_ms": None}, False)
        for change in (dict(bytes=393598), dict(frames=196799), dict(pipe_closed=False),
                       dict(child_exited=False), dict(q_sent_ms=4099), dict(exit_ms=-1),
                       dict(packets=True)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                verify.validate_receipt({**receipt, **change}, True)
        with self.assertRaises(ValueError):
            verify.validate_receipt(receipt, False)

    def test_demux_counts_and_missing_summary(self):
        summary = dict(bytes_read=237568, samples_decoded=114688, decode_errors=0)
        verify.validate_demux(summary)
        for change in (dict(bytes_read=393602), dict(bytes_read=237567),
                       dict(samples_decoded=118785), dict(decode_errors=1)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                verify.validate_demux({**summary, **change})
        with self.assertRaises(ValueError):
            verify.validate_demux(None)

    def test_outcome_does_not_hide_natural_eof_deficit(self):
        self.assertEqual(verify.comparison(196800, 114688), "q_shorter_than_eof")
        self.assertEqual(verify.comparison(196800, 196800), "within_one_aac_frame")
        self.assertEqual(verify.comparison(190000, 114688), "natural_eof_not_conserved")


if __name__ == "__main__":
    unittest.main()
