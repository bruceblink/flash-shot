#!/usr/bin/env python3
"""独立核对单屏 Retina 截图中的 AppKit 4×4 色块；仅输出采样点。"""

import argparse
import hashlib
import json
import math
import struct
import sys
import zlib
from pathlib import Path


# ColorGrid.swift 的从上到下、从左到右的 sRGB 色块。
COLORS = (
    (0xFF0000, 0xFF8000, 0x80FF00, 0x00FF00),
    (0xFF00FF, 0xFFFFFF, 0x808080, 0x00FFFF),
    (0x8000FF, 0x202020, 0xC0C0C0, 0x0080FF),
    (0x0000FF, 0x004080, 0x808000, 0xFFFF00),
)
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"
MAX_PIXELS = 67_108_864


def paeth(left, above, corner):
    prediction = left + above - corner
    distances = (abs(prediction - left), abs(prediction - above), abs(prediction - corner))
    return (left, above, corner)[distances.index(min(distances))]


def unfilter_row(encoded, previous, channels, kind):
    """按 PNG 规范还原一行；通道顺序由 IHDR 决定。"""
    if kind not in range(5):
        raise ValueError(f"unsupported PNG filter: {kind}")
    row = bytearray(encoded)
    if kind == 0:
        return row
    for i in range(len(row)):
        left = row[i - channels] if i >= channels else 0
        above = previous[i]
        corner = previous[i - channels] if i >= channels else 0
        if kind == 1:
            predictor = left
        elif kind == 2:
            predictor = above
        elif kind == 3:
            predictor = (left + above) // 2
        else:
            predictor = paeth(left, above, corner)
        row[i] = (row[i] + predictor) & 255
    return row


def decode_samples(data, points):
    """独立解码非隔行的 8 位 RGB/RGBA PNG，只保留指定坐标的 RGBA。"""
    if not data.startswith(PNG_SIGNATURE):
        raise ValueError("invalid PNG signature")
    offset, header, compressed, ended = 8, None, bytearray(), False
    while offset < len(data):
        if len(data) - offset < 12:
            raise ValueError("truncated PNG chunk")
        size = struct.unpack_from(">I", data, offset)[0]
        tag = data[offset + 4:offset + 8]
        end = offset + 12 + size
        if end > len(data):
            raise ValueError("truncated PNG payload")
        payload = data[offset + 8:end - 4]
        crc = struct.unpack_from(">I", data, end - 4)[0]
        if zlib.crc32(tag + payload) & 0xFFFFFFFF != crc:
            raise ValueError("invalid PNG CRC")
        if tag == b"IHDR":
            if header is not None or offset != 8 or size != 13:
                raise ValueError("invalid PNG header")
            header = struct.unpack(">IIBBBBB", payload)
        elif tag == b"IDAT":
            if header is None:
                raise ValueError("missing PNG header")
            compressed.extend(payload)
        elif tag == b"IEND":
            if size or end != len(data):
                raise ValueError("invalid PNG end")
            ended = True
            break
        elif tag[0] & 32 == 0 and tag != b"PLTE":
            raise ValueError("unsupported critical PNG chunk")
        offset = end
    if not header or not compressed or not ended:
        raise ValueError("incomplete PNG")
    width, height, depth, color, compression, filtering, interlace = header
    if (not width or not height or width * height > MAX_PIXELS or depth != 8
            or color not in (2, 6) or compression or filtering or interlace):
        raise ValueError("requires bounded noninterlaced 8-bit RGB/RGBA PNG")
    channels = 3 if color == 2 else 4
    stride = width * channels
    expected_size = (stride + 1) * height
    inflater = zlib.decompressobj()
    raw = inflater.decompress(compressed, expected_size + 1)
    if len(raw) != expected_size or not inflater.eof or inflater.unused_data:
        raise ValueError("invalid PNG decompressed size")
    by_row = {}
    for x, y in points:
        if not (0 <= x < width and 0 <= y < height):
            raise ValueError("sample outside image")
        by_row.setdefault(y, []).append(x)
    samples = {}
    previous = bytearray(stride)
    for y in range(height):
        start = y * (stride + 1)
        row = unfilter_row(raw[start + 1:start + 1 + stride], previous, channels, raw[start])
        for x in by_row.get(y, ()):
            pixel = tuple(row[x * channels:(x + 1) * channels])
            samples[x, y] = pixel if channels == 4 else (*pixel, 255)
        previous = row
    return width, height, samples


def sample_points(geometry, metadata):
    """单块主屏以左下角为 AppKit 原点；PNG 像素以左上角为原点。"""
    def number(obj, key):
        value = obj[key]
        if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
            raise ValueError(f"invalid numeric field: {key}")
        return value

    width, height = number(metadata, "width"), number(metadata, "height")
    scale = number(geometry, "backing_scale")
    if (int(width) != width or int(height) != height or width <= 0 or height <= 0
            or scale <= 0 or abs(scale - number(metadata, "scale_factor")) > 0.001):
        raise ValueError("invalid image dimensions or backing scale mismatch")
    x, y = number(geometry, "content_x"), number(geometry, "content_y")
    w, h = number(geometry, "content_width"), number(geometry, "content_height")
    if w <= 0 or h <= 0 or x < 0 or y < 0 or (x + w) * scale > width or (y + h) * scale > height:
        raise ValueError("grid content outside primary display")
    points = []
    for row in range(4):
        for col in range(4):
            px = math.floor((x + (col + 0.5) * w / 4) * scale)
            py = math.floor(height - (y + h - (row + 0.5) * h / 4) * scale)
            points.append((px, py))
    return points


def verify(data, metadata, geometry, tolerance):
    if not 0 <= tolerance <= 255:
        raise ValueError("tolerance must be between 0 and 255")
    if "png_sha256" in metadata and hashlib.sha256(data).hexdigest() != metadata["png_sha256"]:
        raise ValueError("PNG checksum does not match metadata")
    points = sample_points(geometry, metadata)
    width, height, samples = decode_samples(data, points)
    if (width, height) != (metadata["width"], metadata["height"]):
        raise ValueError("PNG dimensions do not match metadata")
    results = []
    for index, (x, y) in enumerate(points):
        row, col = divmod(index, 4)
        rgb = COLORS[row][col]
        expected = ((rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255, 255)
        actual = samples[x, y]
        passed = all(abs(a - e) <= tolerance for a, e in zip(actual[:3], expected[:3])) and actual[3] == 255
        results.append({"row": row, "column": col, "x": x, "y": y,
                        "expected_rgba": expected, "actual_rgba": actual, "passed": passed})
    return {"passed": all(point["passed"] for point in results), "tolerance": tolerance,
            "width": width, "height": height, "samples": results}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--png", type=Path, required=True)
    parser.add_argument("--metadata", type=Path, required=True)
    parser.add_argument("--geometry", type=Path, required=True)
    parser.add_argument("--tolerance", type=int, default=16)
    args = parser.parse_args()
    try:
        result = verify(args.png.read_bytes(), json.loads(args.metadata.read_text()),
                        json.loads(args.geometry.read_text()), args.tolerance)
    except (OSError, ValueError, KeyError, TypeError, zlib.error) as error:
        print(f"grid verification failed: {error}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2))
    return 0 if result["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
