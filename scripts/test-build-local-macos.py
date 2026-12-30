#!/usr/bin/env python3
"""Offline tests for the local Apple Silicon build helper."""

import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


SPEC = importlib.util.spec_from_file_location(
    "build_local_macos", Path(__file__).with_name("build-local-macos.py")
)
build = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(build)


class LocalBuildTests(unittest.TestCase):
    def test_bundle_metadata_uses_source_identity(self):
        info = build.bundle_info("0.2.1", "a" * 40)
        self.assertEqual(info["CFBundleIdentifier"], "com.github.bruceblink.flash-shot")
        self.assertEqual(info["CFBundleExecutable"], "flash-shot")
        self.assertEqual(info["CFBundleVersion"], "0.2.1")
        self.assertEqual(info["LSMinimumSystemVersion"], "14.0")
        self.assertTrue(info["LSUIElement"])
        self.assertNotIn("LSEnvironment", info)
        self.assertEqual(info["FlashShotSourceCommit"], "a" * 40)
        self.assertFalse(info["FlashShotSourceDirty"])
        self.assertTrue(build.bundle_info("0.2.1", "a" * 40, dirty=True)["FlashShotSourceDirty"])

    def test_build_command_uses_pinned_target_and_default_features(self):
        command, env = build.cargo_build_options(Path("/repo"), "/sdk", {"PATH": "/bin"})
        self.assertEqual(command, [
            "cargo", "build", "--locked", "--release", "-p", "flash-shot",
            "--bin", "flash-shot", "--target", "aarch64-apple-darwin",
            "--target-dir", "/repo/target",
        ])
        self.assertEqual(env["SDKROOT"], "/sdk")
        self.assertEqual(env["MACOSX_DEPLOYMENT_TARGET"], "14.0")
        self.assertEqual(env["PATH"], "/bin")

    def test_output_allocation_never_overwrites(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            first = build.allocate_output(root, "0.2.1", "a" * 40)
            (first / "keep").write_text("existing", encoding="utf-8")
            second = build.allocate_output(root, "0.2.1", "a" * 40)
            self.assertNotEqual(first, second)
            self.assertEqual((first / "keep").read_text(encoding="utf-8"), "existing")

    def test_archive_name_distinguishes_dirty_and_repeated_builds(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            outputs = [build.allocate_output(root, "0.2.1", "a" * 40, dirty)
                       for dirty in (False, True, False, True)]
            self.assertEqual(len({output.name for output in outputs}), 4)
            self.assertIn("-dirty", outputs[1].name)
            self.assertIn("-dirty", outputs[3].name)
            for index, output in enumerate(outputs):
                work = root / f"work-{index}"
                work.mkdir()
                with patch.object(build, "command"), patch.object(build, "verify_bundle"), \
                        patch.object(build, "bundle_hashes", return_value={}):
                    archive = build.archive_bundle(output / "Flash Shot.app", output, work)
                self.assertEqual(archive.name, output.name + ".zip")

    def test_sdk_path_must_be_an_absolute_existing_directory(self):
        with tempfile.TemporaryDirectory() as directory:
            self.assertEqual(build.validate_sdk_path(directory), directory)
            for sdk in ("", ".", "relative/sdk", str(Path(directory) / "missing")):
                with self.subTest(sdk=sdk), self.assertRaises(ValueError):
                    build.validate_sdk_path(sdk)

    def test_metadata_rejects_external_libraries_and_wrong_target(self):
        metadata = {
            "deployment": {"minimum_os": "14.0.0"},
            "dynamic_dependencies": [{"install_name": "/usr/lib/libSystem.B.dylib"}],
            "rpaths": [],
        }
        build.validate_macho(metadata)
        for changes in (
            {"deployment": {"minimum_os": "15.0.0"}},
            {"dynamic_dependencies": [{"install_name": "@rpath/libbad.dylib"}]},
            {"rpaths": ["/tmp/lib"]},
        ):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                build.validate_macho(metadata | changes)

    def test_icon_mapping_uses_existing_pixel_sizes(self):
        mapping = dict(build.ICON_FILES)
        self.assertEqual(mapping["icon_16x16@2x.png"], "icon-32.png")
        self.assertEqual(mapping["icon_512x512.png"], "icon-512.png")
        self.assertNotIn("icon_512x512@2x.png", mapping)


if __name__ == "__main__":
    unittest.main()
