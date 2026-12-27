#!/usr/bin/env python3
"""Generate Albatross packaging icons from the source PNGs.

Reproducibility entry point for the task 07 packaging work:

* Reads the source icons from ``assets/icons/`` (the originals are
  never modified).
* Chooses the source variant with the strongest contrast (highest
  opaque-pixel luma range plus maximum channel spread) for the
  Windows ``.ico`` (``.ico`` files do not auto-switch between light
  and dark mode on Explorer/desktop surfaces).
* Writes a multi-size ``.ico`` (16, 24, 32, 48, 64, 128, 256 px) to
  ``assets/packaging/albatross.ico``.
* Writes resized PNGs (16, 32, 48, 64, 128, 256, 512 px) to
  ``assets/packaging/icons/hicolor/<size>x<size>/apps/albatross.png``
  (standard XDG hicolor theme layout).
* Verifies readability of the generated 16 px and 32 px sizes
  (distinct color count and ink fraction).

Only the Python standard library is used (``struct``, ``zlib``).
Usage (from the repository root):

    python3 packaging/generate_icons.py [source.png ...]

Defaults to ``assets/icons/albatross-dark.png`` and
``assets/icons/albatross-light.png``.
"""

from __future__ import annotations

import os
import struct
import sys
import zlib

# Windows .ico entry sizes (task 07).
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
# Linux hicolor PNG sizes (task 07).
LINUX_SIZES = [16, 32, 48, 64, 128, 256, 512]

# Defaults to the two original source icons.
DEFAULT_SOURCES = [
    "assets/icons/albatross-dark.png",
    "assets/icons/albatross-light.png",
]


# --- PNG decoding (8-bit, color type 6 = RGBA, non-interlaced) ---


def _paeth(a: int, b: int, c: int) -> int:
    p = a + b - c
    pa = abs(p - a)
    pb = abs(p - b)
    pc = abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    if pb <= pc:
        return b
    return c


def _decode_png(data: bytes) -> tuple[int, int, list[bytearray]]:
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG file")
    off = 8
    idat = bytearray()
    width = height = bit_depth = color_type = interlace = 0
    while off < len(data):
        length, ctype = struct.unpack(">I4s", data[off : off + 8])
        off += 8
        chunk = data[off : off + length]
        off += length + 4
        if ctype == b"IHDR":
            (width, height, bit_depth, color_type, _c, _f, interlace) = struct.unpack(
                ">IIBBBBB", chunk
            )
        elif ctype == b"IDAT":
            idat.extend(chunk)
        elif ctype == b"IEND":
            break
    if bit_depth != 8 or color_type != 6 or interlace != 0:
        raise ValueError(
            f"unsupported PNG format: bit_depth={bit_depth}, color_type={color_type}, interlace={interlace}"
        )
    raw = zlib.decompress(bytes(idat))
    stride = width * 4
    rows: list[bytearray] = []
    prev = bytearray(stride)
    pos = 0
    for _ in range(height):
        ftype = raw[pos]
        pos += 1
        line = bytearray(raw[pos : pos + stride])
        pos += stride
        if ftype == 1:
            for i in range(4, stride):
                line[i] = (line[i] + line[i - 4]) & 0xFF
        elif ftype == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 0xFF
        elif ftype == 3:
            for i in range(stride):
                a = line[i - 4] if i >= 4 else 0
                line[i] = (line[i] + ((a + prev[i]) >> 1)) & 0xFF
        elif ftype == 4:
            for i in range(stride):
                a = line[i - 4] if i >= 4 else 0
                b = prev[i]
                c = prev[i - 4] if i >= 4 else 0
                line[i] = (line[i] + _paeth(a, b, c)) & 0xFF
        elif ftype != 0:
            raise ValueError(f"unknown PNG filter type {ftype}")
        rows.append(line)
        prev = line
    return width, height, rows


# --- PNG encoding (8-bit, color type 6, non-interlaced) ---


def _encode_chunk(ctype: bytes, payload: bytes) -> bytes:
    crc = zlib.crc32(ctype + payload) & 0xFFFFFFFF
    return struct.pack(">I", len(payload)) + ctype + payload + struct.pack(">I", crc)


def _encode_png(width: int, height: int, rows: list[bytearray]) -> bytes:
    out = bytearray(b"\x89PNG\r\n\x1a\n")
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    out += _encode_chunk(b"IHDR", ihdr)
    raw = bytearray()
    for row in rows:
        raw.append(0)
        raw.extend(row)
    out += _encode_chunk(b"IDAT", zlib.compress(bytes(raw), 6))
    out += _encode_chunk(b"IEND", b"")
    return bytes(out)


# --- Resizing (area average via per-row prefix sums) ---


def _prefix_sums(rows: list[bytearray], width: int) -> list[list[list[int]]]:
    """Per row, per channel, cumulative sums (prefix[c][x] = sum of
    channel c over pixels [0, x) of that row)."""
    prefix: list[list[list[int]]] = []
    for row in rows:
        per_row: list[list[int]] = [[0] * (width + 1) for _ in range(4)]
        for c in range(4):
            running = 0
            for x in range(width):
                running += row[x * 4 + c]
                per_row[c][x + 1] = running
        prefix.append(per_row)
    return prefix


def resize_pixels(width: int, height: int, rows: list[bytearray], out_w: int, out_h: int) -> list[bytearray]:
    prefix = _prefix_sums(rows, width)
    out_rows: list[bytearray] = []
    for y in range(out_h):
        y0 = y * height // out_h
        y1 = (y + 1) * height // out_h
        line = bytearray(out_w * 4)
        for x in range(out_w):
            x0 = x * width // out_w
            x1 = (x + 1) * width // out_w
            count = (y1 - y0) * (x1 - x0)
            for c in range(4):
                total = 0
                for yy in range(y0, y1):
                    total += prefix[yy][c][x1] - prefix[yy][c][x0]
                line[x * 4 + c] = (total + count // 2) // count
        out_rows.append(line)
    return out_rows


# --- Icon statistics (readability verification) ---


def icon_stats(rows: list[bytearray], width: int, height: int) -> dict:
    colors = set()
    ink = 0
    total = 0
    for y in range(height):
        row = rows[y]
        for x in range(width):
            i = x * 4
            rgba = (row[i], row[i + 1], row[i + 2], row[i + 3])
            colors.add(rgba)
            if rgba[3] > 0:
                ink += 1
            total += 1
    return {"distinct_colors": len(colors), "ink_fraction": ink / total if total else 0.0}


# --- Contrast metric for choosing the source variant ---


def contrast_score(rows: list[bytearray], width: int, height: int) -> float:
    luma_min = 255
    luma_max = 0
    spread_max = 0
    for y in range(0, height, 2):
        row = rows[y]
        for x in range(0, width, 2):
            i = x * 4
            r, g, b, a = row[i], row[i + 1], row[i + 2], row[i + 3]
            if a > 0:
                luma = (r * 299 + g * 587 + b * 114) // 1000
                luma_min = min(luma_min, luma)
                luma_max = max(luma_max, luma)
                spread_max = max(spread_max, max(r, g, b) - min(r, g, b))
    if luma_min == 255:
        return 0.0
    return (luma_max - luma_min) + spread_max


# --- .ico writing (classic BMP entries) ---


def _bmp_entry(size: int, rows: list[bytearray]) -> bytes:
    # biHeight is negative so BITMAPINFOHEADER implies bottom-up rows.
    header = struct.pack(
        "<IiiHHIIiiII",
        40,
        size,
        -size,
        1,
        32,
        0,
        size * size * 4,
        0,
        0,
        0,
        0,
    )
    pixels = bytearray()
    for row in reversed(rows):
        pixels.extend(row)
    return header + pixels


def write_ico(path: str, rows_by_size: dict[int, list[bytearray]]) -> None:
    count = len(ICO_SIZES)
    offset = 6 + 16 * count
    entries = []
    for size in ICO_SIZES:
        bmp = _bmp_entry(size, rows_by_size[size])
        entries.append((size, len(bmp), offset))
        offset += len(bmp)
    out = bytearray()
    out += struct.pack("<HHH", 0, 1, count)
    for size, byte_len, entry_off in entries:
        # A size of 256 is stored as 0 in the 1-byte fields.
        width_byte = 0 if size == 256 else size
        height_byte = 0 if size == 256 else size
        out += struct.pack(
            "<BBBBHHII",
            width_byte,
            height_byte,
            0,
            0,
            1,
            32,
            byte_len,
            entry_off,
        )
    for size, _byte_len, _off in entries:
        out += _bmp_entry(size, rows_by_size[size])
    with open(path, "wb") as fh:
        fh.write(bytes(out))


# --- Main ---


def main(argv: list[str]) -> int:
    repo = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    sources = argv[1:] or DEFAULT_SOURCES
    if not sources:
        print("no source PNGs given", file=sys.stderr)
        return 1

    decoded = []
    for src in sources:
        with open(os.path.join(repo, src), "rb") as fh:
            data = fh.read()
        w, h, rows = _decode_png(data)
        decoded.append((src, w, h, rows, contrast_score(rows, w, h)))

    chosen = max(decoded, key=lambda item: item[4])
    print(f"chosen source (strongest contrast): {chosen[0]}")
    for item in decoded:
        print(f"  {item[0]}: contrast={item[4]:.1f}")

    out_dir = os.path.join(repo, "assets", "packaging")
    os.makedirs(out_dir, exist_ok=True)

    rows_by_size: dict[int, list[bytearray]] = {}
    for size in sorted(set(ICO_SIZES) | set(LINUX_SIZES)):
        rows_by_size[size] = resize_pixels(chosen[1], chosen[2], chosen[3], size, size)

    ico_path = os.path.join(out_dir, "albatross.ico")
    write_ico(ico_path, rows_by_size)

    for size in LINUX_SIZES:
        rows = rows_by_size[size]
        png = _encode_png(size, size, rows)
        dest_dir = os.path.join(out_dir, "icons", "hicolor", f"{size}x{size}", "apps")
        os.makedirs(dest_dir, exist_ok=True)
        with open(os.path.join(dest_dir, "albatross.png"), "wb") as fh:
            fh.write(png)

    print("readability check (16 px and 32 px):")
    for size in (16, 32):
        stats = icon_stats(rows_by_size[size], size, size)
        print(f"  {size}px: distinct_colors={stats['distinct_colors']}, ink_fraction={stats['ink_fraction']:.3f}")
        if size == 16 and (stats["distinct_colors"] < 4 or stats["ink_fraction"] < 0.05):
            raise SystemExit(f"16 px icon looks unreadable: {stats}")
        if size == 32 and (stats["distinct_colors"] < 8 or stats["ink_fraction"] < 0.10):
            raise SystemExit(f"32 px icon looks unreadable: {stats}")

    print(f"wrote {ico_path}")
    for size in LINUX_SIZES:
        print(f"wrote hicolor icon {size}x{size}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
