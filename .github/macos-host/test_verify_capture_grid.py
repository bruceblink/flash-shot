import hashlib
import json
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib
from pathlib import Path

from verify_capture_grid import decode_samples, sample_points, verify


def chunk(tag, payload):
    return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", zlib.crc32(tag + payload) & 0xFFFFFFFF)


def png(rows, channels=4):
    """生成带五种行滤波的测试 PNG，使用独立的编码预测值。"""
    width, height = len(rows[0]) // channels, len(rows)
    previous = bytes(len(rows[0]))
    data = bytearray()
    for y, row in enumerate(rows):
        kind = y % 5
        data.append(kind)
        for i, value in enumerate(row):
            a = row[i - channels] if i >= channels else 0
            b = previous[i]
            c = previous[i - channels] if i >= channels else 0
            p = a + b - c
            pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
            predictor = (a if pa <= pb and pa <= pc else b if pb <= pc else c)
            predictor = (0, a, b, (a + b) // 2, predictor)[kind]
            data.append((value - predictor) & 255)
        previous = row
    header = struct.pack(">IIBBBBB", width, height, 8, 6 if channels == 4 else 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(data)) + chunk(b"IEND", b""))


GEOMETRY = {"content_x": 2, "content_y": 3, "content_width": 8,
            "content_height": 8, "backing_scale": 2}
METADATA = {"width": 24, "height": 28, "scale_factor": 2}
GRID = (("ff0000", "ff8000", "80ff00", "00ff00"),
        ("ff00ff", "ffffff", "808080", "00ffff"),
        ("8000ff", "202020", "c0c0c0", "0080ff"),
        ("0000ff", "004080", "808000", "ffff00"))


def grid_rows():
    # 内容位于屏幕 x=4..19、y=6..21；PNG 行号从顶部开始。
    rows = [bytearray(24 * 4) for _ in range(28)]
    for row in range(4):
        for col in range(4):
            pixel = bytes.fromhex(GRID[row][col]) + b"\xff"
            for y in range(6 + 4 * row, 10 + 4 * row):
                for x in range(4 + 4 * col, 8 + 4 * col):
                    rows[y][x * 4:x * 4 + 4] = pixel
    return rows


class GridVerificationTests(unittest.TestCase):
    def test_coordinates_account_for_scale_and_bottom_left_origin(self):
        points = sample_points(GEOMETRY, METADATA)
        self.assertEqual((points[0], points[3], points[12], points[15]),
                         ((6, 8), (18, 8), (6, 20), (18, 20)))
        result = verify(png(grid_rows()), METADATA, GEOMETRY, 0)
        self.assertTrue(result["passed"])
        self.assertEqual(len(result["samples"]), 16)

    def test_decoder_reconstructs_all_filters_and_rgb_channel_order(self):
        for channels in (3, 4):
            rows = [bytes((i * 37 + y * 43) & 255 for i in range(7 * channels)) for y in range(11)]
            points = [(x, y) for y in range(11) for x in range(7)]
            width, height, pixels = decode_samples(png(rows, channels), points)
            self.assertEqual((width, height), (7, 11))
            for x, y in points:
                expected = tuple(rows[y][x * channels:(x + 1) * channels])
                self.assertEqual(pixels[x, y], expected if channels == 4 else (*expected, 255))

    def test_swapped_channels_inverted_rows_and_alpha_fail(self):
        rows = grid_rows()
        for row in rows:
            for offset in range(0, len(row), 4):
                row[offset], row[offset + 2] = row[offset + 2], row[offset]
        self.assertFalse(verify(png(rows), METADATA, GEOMETRY, 0)["passed"])
        inverted = grid_rows()
        inverted[6:22] = inverted[6:22][::-1]
        self.assertFalse(verify(png(inverted), METADATA, GEOMETRY, 0)["passed"])
        rows = grid_rows()
        rows[8][6 * 4 + 3] = 254
        self.assertFalse(verify(png(rows), METADATA, GEOMETRY, 255)["passed"])

    def test_tolerance_is_per_channel_and_invalid_inputs_fail(self):
        rows = grid_rows()
        rows[8][6 * 4] = 240
        data = png(rows)
        self.assertTrue(verify(data, METADATA, GEOMETRY, 15)["passed"])
        self.assertFalse(verify(data, METADATA, GEOMETRY, 14)["passed"])
        with self.assertRaises(ValueError):
            verify(data, {**METADATA, "png_sha256": "bad"}, GEOMETRY, 15)
        with self.assertRaises(ValueError):
            verify(data, {**METADATA, "scale_factor": 1}, GEOMETRY, 15)
        with self.assertRaises(ValueError):
            verify(data, METADATA, {**GEOMETRY, "content_x": 100}, 15)
        damaged = bytearray(data)
        damaged[30] ^= 1
        with self.assertRaises(ValueError):
            decode_samples(damaged, [(0, 0)])

    def test_cli_returns_failure_for_mismatch_and_never_claims_pass(self):
        script = Path(__file__).with_name("verify_capture_grid.py")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            image, metadata, geometry = (root / name for name in ("capture.png", "metadata.json", "geometry.json"))
            data = png(grid_rows())
            image.write_bytes(data)
            metadata.write_text(json.dumps({**METADATA, "png_sha256": hashlib.sha256(data).hexdigest()}))
            geometry.write_text(json.dumps(GEOMETRY))
            command = [sys.executable, str(script), "--png", str(image), "--metadata", str(metadata),
                       "--geometry", str(geometry), "--tolerance", "0"]
            result = subprocess.run(command, capture_output=True, text=True, check=False)
            self.assertEqual(result.returncode, 0)
            self.assertTrue(json.loads(result.stdout)["passed"])
            geometry.write_text(json.dumps({**GEOMETRY, "content_y": 2}))
            result = subprocess.run(command, capture_output=True, text=True, check=False)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(json.loads(result.stdout)["passed"])
            metadata.write_text("{}")
            result = subprocess.run(command, capture_output=True, text=True, check=False)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(result.stdout, "")


if __name__ == "__main__":
    unittest.main()
