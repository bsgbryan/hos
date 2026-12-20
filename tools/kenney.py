#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Pack Kenney's Micro Roguelike 1.4 (CC0) for HOS, preserving PNG indices.

Artwork: https://kenney.nl/assets/micro-roguelike (see the asset's License.txt).
Layout: 160 row-major 8x8 tiles, then 256 straight RGBA entries.
"""

import argparse
from pathlib import Path
import struct

import zlib

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / 'assets/kenney_micro-roguelike/Tilemap/colored_tilemap_packed.png'
OUTPUT = ROOT / 'src/kenney.bin'
SIGNATURE = b'\x89PNG\r\n\x1a\n'
WIDTH, HEIGHT, TILE = 128, 80, 8


def chunks(png):
    if not png.startswith(SIGNATURE):
        raise ValueError('invalid PNG signature')
    pos = len(SIGNATURE)
    while pos < len(png):
        if len(png) - pos < 12:
            raise ValueError('truncated PNG chunk')
        size, kind = struct.unpack_from('>I4s', png, pos)
        if not kind.isalpha() or kind[2:3].islower():
            raise ValueError(f'invalid PNG chunk type {kind!r}')
        end = pos + 8 + size
        if end + 4 > len(png):
            raise ValueError(f'truncated {kind.decode()} chunk')
        crc, = struct.unpack_from('>I', png, end)
        if zlib.crc32(png[pos + 4:end]) != crc:
            raise ValueError(f'{kind.decode()} CRC mismatch')
        yield kind, png[pos + 8:end]
        pos = end + 4
        if kind == b'IEND':
            if pos != len(png):
                raise ValueError('trailing bytes after IEND')
            return
    raise ValueError('missing IEND')


def scanlines(compressed, colors):
    expected = HEIGHT * (WIDTH + 1)
    stream = zlib.decompressobj()
    try:
        raw = stream.decompress(compressed, expected + 1)
    except zlib.error as exc:
        raise ValueError('invalid IDAT zlib stream') from exc
    if len(raw) != expected:
        raise ValueError(f'expected {expected} decompressed bytes, got {len(raw)}' +
                         (' or more' if len(raw) > expected else ''))
    if not stream.eof or stream.unused_data:
        raise ValueError('incomplete or trailing IDAT zlib data')

    rows = []
    above = bytes(WIDTH)
    for y in range(HEIGHT):
        start = y * (WIDTH + 1)
        mode = raw[start]
        if mode > 4:
            raise ValueError(f'invalid PNG filter {mode} on row {y}')
        row = bytearray(raw[start + 1:start + 1 + WIDTH])
        if mode:
            for x, value in enumerate(row):
                left = row[x - 1] if x else 0
                up = above[x]
                if mode == 1:
                    predictor = left
                elif mode == 2:
                    predictor = up
                elif mode == 3:
                    predictor = (left + up) // 2
                else:
                    corner = above[x - 1] if x else 0
                    p = left + up - corner
                    predictor = min((left, up, corner), key=lambda v: abs(p - v))
                row[x] = (value + predictor) & 255
        if max(row) >= colors:
            raise ValueError(f'palette index out of range on row {y}')
        rows.append(row)
        above = row
    return rows


def convert(png):
    parts = chunks(png)
    kind, header = next(parts)
    if kind != b'IHDR' or len(header) != 13:
        raise ValueError('expected 13-byte IHDR first')
    if struct.unpack('>IIBBBBB', header) != (WIDTH, HEIGHT, 8, 3, 0, 0, 0):
        raise ValueError('expected 128x80 non-interlaced 8-bit indexed PNG with standard compression and filtering')

    palette = alpha = b''
    compressed = None
    previous = None
    for kind, data in parts:
        if kind == b'PLTE':
            if palette or not 0 < len(data) <= 768 or len(data) % 3:
                raise ValueError('invalid or duplicate PLTE')
            palette = data
        elif kind == b'tRNS':
            if alpha or compressed is not None or not 0 < len(data) <= len(palette) // 3:
                raise ValueError('invalid, misplaced or duplicate tRNS')
            alpha = data
        elif kind == b'IDAT':
            if not palette:
                raise ValueError('missing PLTE before IDAT')
            if compressed is None:
                compressed = bytearray()
            elif previous != b'IDAT':
                raise ValueError('nonconsecutive IDAT chunks')
            compressed.extend(data)
        elif kind == b'IEND':
            if data:
                raise ValueError('nonempty IEND')
        elif kind[0:1].isupper():
            raise ValueError(f'unexpected critical chunk {kind.decode()}')
        previous = kind
    if not compressed:
        raise ValueError('missing or empty IDAT')

    colors = len(palette) // 3
    rows = scanlines(compressed, colors)
    tiles = b''.join(row[x:x + TILE]
                     for y in range(0, HEIGHT, TILE)
                     for x in range(0, WIDTH, TILE)
                     for row in rows[y:y + TILE])
    # Missing tRNS entries are opaque; unused palette slots are transparent black.
    rgba = b''.join(bytes(entry) for entry in zip(palette[::3], palette[1::3],
                                                  palette[2::3], alpha.ljust(colors, b'\xff')))
    return tiles + rgba.ljust(256 * 4, b'\0')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true', help='verify src/kenney.bin without writing')
    args = parser.parse_args()
    try:
        packed = convert(SOURCE.read_bytes())
    except (OSError, ValueError) as exc:
        parser.exit(1, f'{SOURCE}: {exc}\n')
    try:
        if args.check:
            if not OUTPUT.exists() or OUTPUT.read_bytes() != packed:
                parser.exit(1, f'{OUTPUT} missing or stale; run python3 tools/kenney.py\n')
        else:
            OUTPUT.write_bytes(packed)
    except OSError as exc:
        parser.exit(1, f'{OUTPUT}: {exc}\n')


if __name__ == '__main__':
    main()
