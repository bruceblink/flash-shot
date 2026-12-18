import pathlib
import tempfile
import unittest
from unittest.mock import Mock

from probe import collect, native_smoke


PIN = "1.100.1"


class HostProbeTests(unittest.TestCase):
    def setUp(self):
        self.answers = {
            ("uname", "-s"): "Darwin",
            ("uname", "-m"): "arm64",
            ("sysctl", "-n", "hw.optional.arm64"): "1",
            ("rustc", "-vV"): f"rustc {PIN}\nhost: aarch64-apple-darwin\nrelease: {PIN}",
            ("sw_vers", "-productVersion"): "15.7.1",
            ("xcrun", "--sdk", "macosx", "--show-sdk-version"): "15.5",
            ("sysctl", "-n", "hw.model"): "VirtualMac2,1",
            ("xcodebuild", "-version"): "Xcode 16.4\nBuild version 16F6",
            ("cargo", "--version"): f"cargo {PIN}",
            ("git", "rev-parse", "HEAD"): "a" * 40,
            ("git", "rev-parse", "HEAD^{tree}"): "b" * 40,
        }
        self.run = Mock(side_effect=lambda *args: self.answers[args])

    def test_native_arm64_metadata(self):
        report = collect(self.run, PIN)
        self.assertEqual(report["architecture"], "arm64")
        self.assertEqual(report["rust_host"], "aarch64-apple-darwin")
        self.assertEqual(report["tree"], "b" * 40)
        self.assertEqual(report["sdk_version"], "15.5")

    def test_linux_rejected_before_other_probes(self):
        self.answers[("uname", "-s")] = "Linux"
        with self.assertRaisesRegex(RuntimeError, "native macOS"):
            collect(self.run, PIN)
        self.run.assert_called_once_with("uname", "-s")

    def test_intel_or_translated_process_rejected(self):
        self.answers[("uname", "-m")] = "x86_64"
        with self.assertRaisesRegex(RuntimeError, "arm64 process"):
            collect(self.run, PIN)

    def test_wrong_hardware_rejected(self):
        self.answers[("sysctl", "-n", "hw.optional.arm64")] = "0"
        with self.assertRaisesRegex(RuntimeError, "Apple Silicon"):
            collect(self.run, PIN)

    def test_wrong_rust_host_rejected(self):
        self.answers[("rustc", "-vV")] = f"host: x86_64-apple-darwin\nrelease: {PIN}"
        with self.assertRaisesRegex(RuntimeError, "Rust compiler"):
            collect(self.run, PIN)

    def test_wrong_rust_release_rejected(self):
        self.answers[("rustc", "-vV")] = "host: aarch64-apple-darwin\nrelease: 1.99.0"
        with self.assertRaisesRegex(RuntimeError, "toolchain"):
            collect(self.run, PIN)

    def test_invalid_sdk_rejected(self):
        self.answers[("xcrun", "--sdk", "macosx", "--show-sdk-version")] = ""
        with self.assertRaisesRegex(RuntimeError, "SDK"):
            collect(self.run, PIN)

    def test_native_executable_is_compiled_and_run(self):
        run = Mock(side_effect=["", "aarch64-macos"])
        with tempfile.TemporaryDirectory() as directory:
            native_smoke(run, directory)
            self.assertTrue((pathlib.Path(directory) / "host_probe.rs").is_file())
            run.assert_any_call("rustc", "--target", "aarch64-apple-darwin",
                                str(pathlib.Path(directory) / "host_probe.rs"),
                                "-o", str(pathlib.Path(directory) / "host_probe"))
            run.assert_called_with(str(pathlib.Path(directory) / "host_probe"))

    def test_native_executable_mismatch_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            with self.assertRaisesRegex(RuntimeError, "did not run"):
                native_smoke(Mock(side_effect=["", "x86_64-macos"]), directory)


if __name__ == "__main__":
    unittest.main()
