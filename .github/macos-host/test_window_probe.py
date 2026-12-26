import hashlib
import io
import json
import pathlib
import subprocess
import tempfile
import unittest
from contextlib import redirect_stdout
from unittest.mock import Mock, patch

from window_probe import (PACKAGE, TARGET, build_window_probe, exercise_cycle, main,
                          exercise_relaunch)


class WindowProbeTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.directory = pathlib.Path(self.temp.name).resolve()
        self.binary = self.directory / TARGET / "debug" / PACKAGE
        self.run = Mock(return_value="arm64")
        self.build = Mock(side_effect=self.write)
        self.process = Mock()
        self.process.poll.return_value = None
        self.process.wait.return_value = 0
        self.start = Mock(return_value=self.process)
        self.confirm = Mock()
        self.cleanup = Mock()

    def write(self, *args):
        self.binary.parent.mkdir(parents=True, exist_ok=True)
        self.binary.write_bytes(b"probe")

    def test_build_selects_isolated_locked_probe(self):
        with patch("window_probe.inspect_macho", return_value={"deployment": "fixture"}) as inspect:
            binary, report = build_window_probe(self.run, self.build, self.directory)
        inspect.assert_called_once_with(self.binary)
        self.assertEqual(report["macho_metadata"], {"deployment": "fixture"})
        self.assertEqual(binary, self.binary)
        self.build.assert_called_once_with(
            "cargo", "build", "--locked", "--package", PACKAGE, "--bin",
            PACKAGE, "--target", TARGET, "--target-dir", str(self.directory))
        self.run.assert_called_once_with("lipo", "-archs", str(binary))
        self.assertEqual(report["binary_sha256"], hashlib.sha256(b"probe").hexdigest())

    def test_arm64_lipo_result_cannot_replace_macho_validation(self):
        with self.assertRaisesRegex(ValueError, "Mach-O header"):
            build_window_probe(self.run, self.build, self.directory)

    def test_build_rejects_universal_binary(self):
        self.run.return_value = "arm64 x86_64"
        with self.assertRaisesRegex(RuntimeError, "exclusively arm64"):
            build_window_probe(self.run, self.build, self.directory)

    def test_build_rejects_missing_binary(self):
        with self.assertRaisesRegex(RuntimeError, "missing"):
            build_window_probe(self.run, Mock(), self.directory)

    def test_build_rejects_previous_binary(self):
        self.write()
        with self.assertRaisesRegex(RuntimeError, "already exists"):
            build_window_probe(self.run, self.build, self.directory)
        self.build.assert_not_called()

    def cycle(self):
        return exercise_cycle(self.binary, self.directory, self.start, self.confirm, self.cleanup)

    def test_two_cycles_require_actual_process_launch_and_exit(self):
        second_process = Mock()
        second_process.poll.return_value = None
        second_process.wait.return_value = 0
        self.start.side_effect = [self.process, second_process]
        cycles = exercise_relaunch(self.binary, self.directory, self.start, self.confirm, self.cleanup)
        self.assertEqual(len(cycles), 2)
        self.assertEqual(self.start.call_count, 2)
        self.assertEqual(self.confirm.call_count, 8)
        self.assertTrue(all(cycle["same_process_reopen_operator_confirmed"] for cycle in cycles))
        self.process.wait.assert_called_once_with(timeout=20)
        second_process.wait.assert_called_once_with(timeout=20)
        self.cleanup.assert_not_called()

    def test_early_exit_cannot_be_confirmed(self):
        self.process.poll.return_value = 0
        with self.assertRaisesRegex(RuntimeError, "before observation"):
            self.cycle()
        self.confirm.assert_not_called()
        self.cleanup.assert_called_once_with(self.process)

    def test_operator_refusal_cleans_up(self):
        self.confirm.side_effect = RuntimeError("not observed")
        with self.assertRaisesRegex(RuntimeError, "not observed"):
            self.cycle()
        self.cleanup.assert_called_once_with(self.process)

    def test_timeout_cleans_up(self):
        self.process.wait.side_effect = subprocess.TimeoutExpired("probe", 20)
        with self.assertRaises(subprocess.TimeoutExpired):
            self.cycle()
        self.cleanup.assert_called_once_with(self.process)

    def test_close_that_exits_cannot_verify_reopen(self):
        self.process.poll.side_effect = [None, None, 0]
        with self.assertRaisesRegex(RuntimeError, "exited when its window closed"):
            self.cycle()
        self.assertEqual(self.confirm.call_count, 2)
        self.cleanup.assert_called_once_with(self.process)

    def test_default_mode_never_launches_desktop(self):
        (self.directory / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "1.100.1"\n')
        report = {"commit": "head", "hardware_model": "VirtualMac2,1"}
        command_result = ["", "", "head"]
        with patch("window_probe.ROOT", self.directory), \
             patch("window_probe.sys.argv", ["window_probe.py"]), \
             patch("window_probe.collect", return_value=report), \
             patch("window_probe.command", side_effect=command_result), \
             patch("window_probe.build_window_probe", return_value=(self.binary, {"window_probe_build": "passed"})), \
             patch("window_probe.exercise_relaunch") as exercise, \
             redirect_stdout(io.StringIO()) as output:
            main()
        exercise.assert_not_called()
        evidence = json.loads(output.getvalue())
        self.assertEqual(evidence["evidence_kind"], "build_only")
        self.assertFalse(evidence["desktop_access"])
        self.assertFalse(evidence["app_window_verified"])
        self.assertEqual(evidence["operator_cycles"], [])

    def test_virtual_mac_rejected_before_build_or_launch(self):
        (self.directory / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "1.100.1"\n')
        with patch("window_probe.ROOT", self.directory), \
             patch("window_probe.sys.argv", ["window_probe.py", "--allow-desktop-access"]), \
             patch("window_probe.sys.stdin.isatty", return_value=True), \
             patch("window_probe.collect", return_value={"hardware_model": "VirtualMac2,1"}), \
             patch("window_probe.build_window_probe") as compile_probe:
            with self.assertRaisesRegex(RuntimeError, "physical Apple Silicon"):
                main()
        compile_probe.assert_not_called()

    def test_explicit_interactive_flag_rejects_non_tty_before_host_probe(self):
        with patch("window_probe.sys.argv", ["window_probe.py", "--allow-desktop-access"]):
            with patch("window_probe.sys.stdin.isatty", return_value=False):
                with patch("window_probe.collect") as collect:
                    with self.assertRaisesRegex(RuntimeError, "operator terminal"):
                        main()
        collect.assert_not_called()

    def test_nonzero_exit_cleans_up(self):
        self.process.wait.return_value = 1
        with self.assertRaisesRegex(RuntimeError, "unsuccessfully"):
            self.cycle()
        self.cleanup.assert_called_once_with(self.process)


if __name__ == "__main__":
    unittest.main()
