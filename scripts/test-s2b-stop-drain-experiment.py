"""Fast regression tests of the diagnostic experiment's validation rules."""
import importlib.util
from pathlib import Path
import unittest

SPEC = importlib.util.spec_from_file_location(
    "experiment", Path(__file__).with_name("s2b-stop-drain-experiment.py"))
experiment = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(experiment)


class StopDrainExperimentTests(unittest.TestCase):
    def test_pcm_exact_size(self):
        pcm = experiment.make_pcm()
        self.assertEqual(len(pcm), experiment.EXPECTED_FRAMES * 2)
        self.assertNotEqual(pcm, bytes(len(pcm)))

    def test_natural_control_and_classification(self):
        frames = experiment.EXPECTED_FRAMES
        tolerance = experiment.AAC_FRAME
        self.assertEqual(experiment.classify(frames, frames - tolerance),
                         "within_one_aac_frame")
        self.assertEqual(experiment.classify(frames, frames - tolerance - 1),
                         "q_shorter_than_eof")
        self.assertEqual(experiment.classify(frames, frames + tolerance + 1),
                         "q_longer_than_eof")
        with self.assertRaises(ValueError):
            experiment.classify(frames - tolerance - 1, frames)

    def test_demux_missing_or_ambiguous_is_not_zero(self):
        line = ("[in#1/s16le] Input stream #1:0 (audio): 22 packets read "
                "(180224 bytes); 21 frames decoded; 0 decode errors (86016 samples);")
        self.assertEqual(experiment.demux_summary(line), {
            "packets_read": 22, "bytes_read": 180224, "frames_decoded": 21,
            "decode_errors": 0, "samples_decoded": 86016})
        self.assertIsNone(experiment.demux_summary("summary unavailable"))
        with self.assertRaises(ValueError):
            experiment.demux_summary(line + "\n" + line)


if __name__ == "__main__":
    unittest.main()
