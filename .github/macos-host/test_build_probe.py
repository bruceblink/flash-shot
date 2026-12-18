import hashlib
import pathlib
import signal
import subprocess
import tempfile
import unittest
from unittest.mock import MagicMock, Mock, patch

from build_probe import build, production_build, TARGET


class ProductionBuildTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.directory = pathlib.Path(self.temp.name).resolve()
        self.binary = self.directory / TARGET / "debug" / "flash-shot"
        self.run = Mock(return_value="arm64")
        self.compile = Mock(side_effect=self.write_binary)

    def write_binary(self, *args):
        self.binary.parent.mkdir(parents=True, exist_ok=True)
        self.binary.write_bytes(b"synthetic binary")

    def test_build_selects_locked_production_target(self):
        with patch("build_probe.inspect_macho", return_value={"deployment": "fixture"}) as inspect:
            report = production_build(self.run, self.compile, self.directory)
        inspect.assert_called_once_with(self.binary)
        self.assertEqual(report["macho_metadata"], {"deployment": "fixture"})
        self.compile.assert_called_once_with(
            "cargo", "build", "--locked", "--package", "flash-shot", "--bin",
            "flash-shot", "--target", TARGET, "--target-dir", str(self.directory),
        )
        self.run.assert_called_once_with("lipo", "-archs", str(self.binary))
        self.assertEqual(report["binary_sha256"],
                         hashlib.sha256(b"synthetic binary").hexdigest())
        self.assertEqual(report["binary_size_bytes"], len(b"synthetic binary"))
        self.assertEqual(report["production_build"], "passed")
        for key in ("app_launched", "desktop_access", "app_window_verified",
                    "minimum_os_verified"):
            self.assertIs(report[key], False)

    def test_arm64_lipo_result_cannot_replace_macho_validation(self):
        with self.assertRaisesRegex(ValueError, "Mach-O header"):
            production_build(self.run, self.compile, self.directory)

    def test_build_failure_does_not_inspect_binary(self):
        self.compile.side_effect = subprocess.CalledProcessError(1, "cargo")
        with self.assertRaises(subprocess.CalledProcessError):
            production_build(self.run, self.compile, self.directory)
        self.run.assert_not_called()

    def test_build_timeout_does_not_inspect_binary(self):
        self.compile.side_effect = subprocess.TimeoutExpired("cargo", 1800)
        with self.assertRaises(subprocess.TimeoutExpired):
            production_build(self.run, self.compile, self.directory)
        self.run.assert_not_called()

    def test_timeout_terminates_owned_process_group_and_waits(self):
        process = MagicMock()
        process.__enter__.return_value = process
        process.pid = 123
        process.wait.side_effect = [subprocess.TimeoutExpired("cargo", 1800), -9]
        with patch("build_probe.subprocess.Popen", return_value=process) as spawn:
            with patch("build_probe.os.killpg") as kill:
                with self.assertRaises(subprocess.TimeoutExpired):
                    build("cargo")
        self.assertTrue(spawn.call_args.kwargs["start_new_session"])
        kill.assert_called_once_with(123, signal.SIGKILL)
        self.assertEqual(process.wait.call_count, 2)

    def test_missing_binary_fails(self):
        with self.assertRaisesRegex(RuntimeError, "expected binary"):
            production_build(self.run, Mock(), self.directory)
        self.run.assert_not_called()

    def test_existing_binary_rejected_before_build(self):
        self.write_binary()
        with self.assertRaisesRegex(RuntimeError, "previous executable"):
            production_build(self.run, self.compile, self.directory)
        self.compile.assert_not_called()

    def test_intel_and_universal_binary_rejected(self):
        for arch in ("x86_64", "x86_64 arm64"):
            with self.subTest(arch=arch):
                self.run.return_value = arch
                with self.assertRaisesRegex(RuntimeError, "exclusively arm64"):
                    production_build(self.run, self.compile, self.directory)
                self.binary.unlink()


if __name__ == "__main__":
    unittest.main()
