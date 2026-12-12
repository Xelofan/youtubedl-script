#!/usr/bin/env python3
"""Generate the app icons (PNG, ICO, ICNS) without any third-party dependency.

Usage: python3 tools/gen_icons.py
Writes into src-tauri/icons/.
"""

import pathlib
import struct
import zlib

SUPERSAMPLE = 4
TOP = (0x2F, 0x6B, 0xFD)
BOTTOM = (0x5B, 0x8C, 0xFF)
ARROW = (0xFF, 0xFF, 0xFF)

OUT = pathlib.Path(__file__).resolve().parent.parent / "src-tauri" / "icons"


def rounded_rect(x, y, left, top, right, bottom, radius):
    if not (left <= x <= right and top <= y <= bottom):
        return False
    cx = min(max(x, left + radius), right - radius)
    cy = min(max(y, top + radius), bottom - radius)
    return (x - cx) ** 2 + (y - cy) ** 2 <= radius**2


def inside_triangle(x, y, center_x, top_y, bottom_y, half_width):
    if not (top_y <= y <= bottom_y):
        return False
    span = half_width * (1.0 - (y - top_y) / (bottom_y - top_y))
    return abs(x - center_x) <= span


def sample(u, v):
    if not rounded_rect(u, v, 0.0, 0.0, 1.0, 1.0, 0.235):
        return None
    stem = rounded_rect(u, v, 0.445, 0.185, 0.555, 0.475, 0.02)
    head = inside_triangle(u, v, 0.5, 0.415, 0.735, 0.205)
    base = rounded_rect(u, v, 0.275, 0.785, 0.725, 0.855, 0.035)
    if stem or head or base:
        return ARROW
    ratio = v
    return tuple(
        round(TOP[i] + (BOTTOM[i] - TOP[i]) * ratio) for i in range(3)
    )


def render(size):
    rows = []
    scale = size * SUPERSAMPLE
    for y in range(size):
        row = bytearray()
        for x in range(size):
            acc = [0, 0, 0, 0]
            for sy in range(SUPERSAMPLE):
                for sx in range(SUPERSAMPLE):
                    u = (x * SUPERSAMPLE + sx + 0.5) / scale
                    v = (y * SUPERSAMPLE + sy + 0.5) / scale
                    color = sample(u, v)
                    if color is None:
                        continue
                    acc[0] += color[0]
                    acc[1] += color[1]
                    acc[2] += color[2]
                    acc[3] += 255
            samples = SUPERSAMPLE * SUPERSAMPLE
            if acc[3] == 0:
                row += b"\x00\x00\x00\x00"
                continue
            covered = acc[3] // 255
            row += bytes(
                [
                    acc[0] // covered,
                    acc[1] // covered,
                    acc[2] // covered,
                    acc[3] // samples,
                ]
            )
        rows.append(bytes(row))
    return rows


def png(size):
    rows = render(size)
    raw = b"".join(b"\x00" + row for row in rows)

    def chunk(tag, data):
        return (
            struct.pack(">I", len(data))
            + tag
            + data
            + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        )

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def ico(sizes):
    images = [(size, png(size)) for size in sizes]
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = b""
    payload = b""
    for size, data in images:
        dimension = 0 if size >= 256 else size
        entries += struct.pack(
            "<BBBBHHII", dimension, dimension, 0, 0, 1, 32, len(data), offset
        )
        payload += data
        offset += len(data)
    return header + entries + payload


def icns(entries):
    body = b""
    for tag, size in entries:
        data = png(size)
        body += tag + struct.pack(">I", len(data) + 8) + data
    return b"icns" + struct.pack(">I", len(body) + 8) + body


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    targets = {
        "32x32.png": 32,
        "128x128.png": 128,
        "128x128@2x.png": 256,
        "icon.png": 512,
    }
    for name, size in targets.items():
        (OUT / name).write_bytes(png(size))
    (OUT / "icon.ico").write_bytes(ico([16, 32, 48, 64, 128, 256]))
    (OUT / "icon.icns").write_bytes(
        icns(
            [
                (b"ic11", 32),
                (b"ic07", 128),
                (b"ic08", 256),
                (b"ic13", 256),
                (b"ic09", 512),
                (b"ic10", 1024),
            ]
        )
    )
    for path in sorted(OUT.iterdir()):
        print(f"{path.name:16} {path.stat().st_size:>8} bytes")


if __name__ == "__main__":
    main()
