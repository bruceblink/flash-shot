import pathlib
import struct
import tempfile
import unittest

from macho_metadata import (CPU_ARM64, LC_BUILD_VERSION, LC_RPATH,
                            LC_VERSION_MIN_MACOSX, MAGIC_64, MH_EXECUTE, inspect_macho)


def packed_version(major, minor=0, patch=0):
    return (major << 16) | (minor << 8) | patch


def build_version(platform=1, minimum=packed_version(13), sdk=packed_version(15, 5)):
    return struct.pack("<6I", LC_BUILD_VERSION, 24, platform, minimum, sdk, 0)


def string_command(identifier, offset, value):
    tail = value.encode() + b"\0"
    size = (offset + len(tail) + 7) // 8 * 8
    return (struct.pack("<III", identifier, size, offset) + bytes(offset - 12)
            + tail + bytes(size - offset - len(tail)))


class MachOMetadataTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.path = pathlib.Path(temp.name) / "probe"

    def image(self, commands, *, magic=MAGIC_64, cpu=CPU_ARM64,
              filetype=MH_EXECUTE, count=None, size=None):
        payload = b"".join(commands)
        self.path.write_bytes(struct.pack("<8I", magic, cpu, 0, filetype,
                              len(commands) if count is None else count,
                              len(payload) if size is None else size, 0, 0) + payload)
        return self.path

    def test_build_version_and_dependencies(self):
        report = inspect_macho(self.image([
            build_version(),
            string_command(0xC, 24, "/usr/lib/libSystem.B.dylib"),
            string_command(0x80000018, 24, "/System/Library/Frameworks/AppKit.framework/AppKit"),
            string_command(LC_RPATH, 12, "@executable_path/../Frameworks"),
        ]))
        self.assertEqual(report["deployment"], {"command": "LC_BUILD_VERSION",
                         "platform": "macOS", "minimum_os": "13.0.0", "sdk": "15.5.0"})
        self.assertEqual(report["dynamic_dependencies"], [
            {"kind": "required", "install_name": "/usr/lib/libSystem.B.dylib"},
            {"kind": "weak", "install_name": "/System/Library/Frameworks/AppKit.framework/AppKit"}])
        self.assertEqual(report["rpaths"], ["@executable_path/../Frameworks"])

    def test_legacy_version_min(self):
        command = struct.pack("<4I", LC_VERSION_MIN_MACOSX, 16,
                              packed_version(10, 15, 7), packed_version(15, 5))
        result = inspect_macho(self.image([command]))
        self.assertEqual(result["deployment"]["minimum_os"], "10.15.7")
        self.assertEqual(result["deployment"]["command"], "LC_VERSION_MIN_MACOSX")

    def test_reject_fat_intel_and_non_executable(self):
        for kwargs in ({"magic": 0xCAFEBABE}, {"cpu": 0x01000007}, {"filetype": 6}):
            with self.subTest(kwargs=kwargs), self.assertRaisesRegex(ValueError, "thin"):
                inspect_macho(self.image([build_version()], **kwargs))

    def test_reject_non_macos_platform(self):
        with self.assertRaisesRegex(ValueError, "not macOS"):
            inspect_macho(self.image([build_version(platform=2)]))

    def test_reject_duplicate_or_missing_deployment(self):
        for commands in ([build_version(), build_version()], [struct.pack("<II", 0x99, 8)]):
            with self.subTest(commands=commands), self.assertRaisesRegex(ValueError, "exactly one"):
                inspect_macho(self.image(commands))

    def test_reject_minimum_exceeding_sdk(self):
        with self.assertRaisesRegex(ValueError, "exceeds"):
            inspect_macho(self.image([build_version(minimum=packed_version(16))]))

    def test_reject_truncated_commands(self):
        with self.assertRaisesRegex(ValueError, "truncated"):
            inspect_macho(self.image([build_version()], size=32))

    def test_reject_invalid_load_command_extent(self):
        with self.assertRaisesRegex(ValueError, "invalid load command size"):
            inspect_macho(self.image([build_version(), struct.pack("<II", 0x99, 0)]))

    def test_reject_invalid_string_offset(self):
        bad = struct.pack("<6I", 0xC, 24, 8, 0, 0, 0)
        with self.assertRaisesRegex(ValueError, "string offset"):
            inspect_macho(self.image([build_version(), bad]))

    def test_reject_truncated_header(self):
        self.path.write_bytes(b"short")
        with self.assertRaisesRegex(ValueError, "header"):
            inspect_macho(self.path)

    def test_reject_excessive_command_size(self):
        with self.assertRaisesRegex(ValueError, "byte size"):
            inspect_macho(self.image([build_version()], size=32 * 1024 * 1024))

    def test_reject_size_mismatch(self):
        with self.assertRaisesRegex(ValueError, "size mismatch"):
            inspect_macho(self.image([build_version(), struct.pack("<II", 0x99, 8)], count=1))


if __name__ == "__main__":
    unittest.main()
