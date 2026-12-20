# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run with python3 -B tests/kenney_test.py; no installed packages required."""

import shutil
import struct
import subprocess
import sys
import tempfile
import time
import unittest
import zlib
from pathlib import Path

# Direct script execution puts tests/, not the repository root, on sys.path.
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from tools import kenney


def chunk(kind, data=b''):
    return (struct.pack('>I', len(data)) + kind + data +
            struct.pack('>I', zlib.crc32(kind + data)))


SIG = b'\x89PNG\r\n\x1a\n'
HEADER = struct.pack('>IIBBBBB', 128, 80, 8, 3, 0, 0, 0)
IHDR = chunk(b'IHDR', HEADER)
PLTE = chunk(b'PLTE', b'abcdef')
TRNS = chunk(b'tRNS', b'\x00')
RAW = bytes(129 * 80)
DATA = zlib.compress(RAW)
IDAT = chunk(b'IDAT', DATA)
END = chunk(b'IEND')
VALID = SIG + IHDR + PLTE + TRNS + IDAT + END


def image(compressed):
    return SIG + IHDR + PLTE + chunk(b'IDAT', compressed) + END


class Packing(unittest.TestCase):
    def test_palette(self):
        for transparency, expected in [
            (b'', b'abc\xffdef\xff'),
            (TRNS, b'abc\x00def\xff'),
            (chunk(b'tRNS', b'\x80\x07'), b'abc\x80def\x07'),
        ]:
            packed = kenney.convert(SIG + IHDR + PLTE + transparency + IDAT + END)
            self.assertEqual(packed, bytes(10240) + expected + bytes(1016))

    def test_filters_tile_order_and_full_palette(self):
        # Vary both coordinates, including wraparound and Paeth ties.
        pixels = [[(x * 71 + y * 43 + x * y) % 256 for x in range(128)]
                  for y in range(80)]
        encoded = bytearray()
        for y, row in enumerate(pixels):
            mode = y % 5
            encoded.append(mode)
            for x, pixel in enumerate(row):
                a = row[x - 1] if x else 0
                b = pixels[y - 1][x] if y else 0
                c = pixels[y - 1][x - 1] if x and y else 0
                da, db, dc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                paeth = a if da <= db and da <= dc else b if db <= dc else c
                prediction = (0, a, b, (a + b) // 2, paeth)[mode]
                encoded.append((pixel - prediction) % 256)
        data = zlib.compress(encoded)
        palette = bytes(range(256)) * 3
        png = (SIG + IHDR + chunk(b'PLTE', palette) + chunk(b'IDAT', data[:1]) +
               chunk(b'IDAT') + chunk(b'IDAT', data[1:]) + END)
        packed = kenney.convert(png)
        for y, row in enumerate(pixels):
            for x, pixel in enumerate(row):
                tile = y // 8 * 16 + x // 8
                self.assertEqual(packed[64 * tile + y % 8 * 8 + x % 8], pixel)
        self.assertEqual(packed[-4:], b'\xfd\xfe\xff\xff')

    def test_real_atlas(self):
        png = kenney.SOURCE.read_bytes()
        packed = kenney.OUTPUT.read_bytes()
        self.assertEqual(len(packed), 11264)
        self.assertEqual(kenney.convert(png), packed)
        # Independently reconstruct source scanlines from the shipped tiles.
        parts = dict(kenney.chunks(png))
        raw = zlib.decompress(parts[b'IDAT'])
        for y in range(80):
            start = y // 8 * 1024 + y % 8 * 8
            row = b''.join(packed[i:i + 8] for i in range(start, start + 1024, 64))
            self.assertEqual(raw[129 * y:129 * (y + 1)], b'\0' + row)
        self.assertEqual(packed[17 * 64:18 * 64], bytes([19]) * 64)
        self.assertEqual(packed[10240:10244], bytes(4))
        self.assertEqual(packed[10240 + 19 * 4:10320], b'\x22\x23\x23\xff')
        self.assertEqual(packed[10320:], bytes(236 * 4))
        for i in range(1, 20):
            offset = 10240 + i * 4
            self.assertEqual(packed[offset:offset + 4], parts[b'PLTE'][3*i:3*i+3] + b'\xff')

    def test_repeated_conversion_budget(self):
        png = kenney.SOURCE.read_bytes()
        expected = kenney.OUTPUT.read_bytes()
        start = time.process_time()
        for _ in range(250):
            self.assertEqual(kenney.convert(png), expected)
        elapsed = time.process_time() - start
        print(f'250 in-memory conversions: {elapsed:.3f}s CPU ({sys.platform}, Python {sys.version.split()[0]})')
        self.assertLess(elapsed, 5.0, 'host budget: 20 ms CPU per real atlas on average')


class Malformed(unittest.TestCase):
    def test_all_truncations_then_recovery(self):
        for length in range(len(VALID)):
            with self.subTest(length=length), self.assertRaises(ValueError):
                kenney.convert(VALID[:length])
        self.assertEqual(len(kenney.convert(VALID)), 11264)

    def test_header(self):
        for offset in (3, 7, 8, 9, 10, 11, 12):
            header = bytearray(HEADER)
            header[offset] ^= 1
            with self.subTest(offset=offset), self.assertRaisesRegex(ValueError, '128x80'):
                kenney.convert(SIG + chunk(b'IHDR', bytes(header)) + PLTE + IDAT + END)

    def test_structure(self):
        prefix = SIG + IHDR
        for reason, png in [
            ('signature', b'not a png'),
            ('IHDR first', SIG + PLTE),
            ('IHDR first', SIG + chunk(b'IHDR', HEADER[:-1])),
            ('critical chunk IHDR', prefix + IHDR),
            ('critical chunk TEST', prefix + chunk(b'TEST')),
            ('chunk type', prefix + chunk(b'te1t')),
            ('chunk type', prefix + chunk(b'text')),
            ('CRC mismatch', VALID[:-1] + bytes([VALID[-1] ^ 1])),
            ('truncated PLTE', prefix + b'\xff' * 4 + PLTE[4:]),
            ('missing PLTE', prefix + IDAT),
            ('duplicate PLTE', prefix + PLTE + PLTE),
            ('tRNS', prefix + TRNS),
            ('tRNS', prefix + PLTE + TRNS * 2),
            ('tRNS', prefix + PLTE + chunk(b'tRNS', b'abc')),
            ('tRNS', prefix + PLTE + chunk(b'tRNS')),
            ('tRNS', prefix + PLTE + IDAT + TRNS),
            ('empty IDAT', prefix + PLTE + END),
            ('empty IDAT', prefix + PLTE + chunk(b'IDAT') + END),
            ('nonconsecutive', prefix + PLTE + chunk(b'IDAT') + chunk(b'tEXt', b'a\0b') + IDAT + END),
            ('missing IEND', VALID[:-12]),
            ('nonempty IEND', VALID[:-12] + chunk(b'IEND', b'a')),
            ('trailing bytes', VALID + END),
        ]:
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                kenney.convert(png)
        for size in (0, 1, 4, 771):
            with self.subTest(size=size), self.assertRaisesRegex(ValueError, 'PLTE'):
                kenney.convert(prefix + chunk(b'PLTE', bytes(size)) + IDAT + END)

    def test_image_data(self):
        for reason, data in [
            ('invalid IDAT', b'bad'),
            ('incomplete', DATA[:-1]),
            ('trailing', DATA + DATA),
            ('10320 decompressed', zlib.compress(RAW[:-1])),
            ('10321 or more', zlib.compress(bytes(4_000_000))),
            ('filter 5 on row 79', zlib.compress(RAW[:-129] + b'\x05' + bytes(128))),
            ('palette index.*79', zlib.compress(RAW[:-1] + b'\x02')),
        ]:
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, reason):
                kenney.convert(image(data))


class CommandLine(unittest.TestCase):
    def test_generate_and_read_only_check(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            script = root / 'tools/kenney.py'
            source = root / kenney.SOURCE.relative_to(kenney.ROOT)
            output = root / 'src/kenney.bin'
            for path in (script, source, output):
                path.parent.mkdir(parents=True)
            shutil.copyfile(kenney.ROOT / 'tools/kenney.py', script)

            def run(*args, error=None):
                result = subprocess.run([sys.executable, '-B', script, *args], cwd=script.parent,
                                        capture_output=True, text=True, timeout=10, check=False)
                self.assertEqual(result.returncode, int(error is not None), result.stderr)
                self.assertEqual(result.stdout, '')
                self.assertEqual(len(result.stderr.splitlines()), int(error is not None))
                if error:
                    self.assertIn(error, result.stderr)

            run(error=source.name)
            source.write_bytes(VALID)
            run('--check', error='missing or stale')
            self.assertFalse(output.exists())
            run()
            self.assertEqual(output.read_bytes(), kenney.convert(VALID))
            before = output.stat().st_mtime_ns
            run('--check')
            self.assertEqual(output.stat().st_mtime_ns, before)
            stale = bytes(11264)
            output.write_bytes(stale)
            run('--check', error='run python3 tools/kenney.py')
            self.assertEqual(output.read_bytes(), stale)
            source.write_bytes(b'broken')
            run(error='invalid PNG signature')
            run('--check', error='invalid PNG signature')
            self.assertEqual(output.read_bytes(), stale)


if __name__ == '__main__':
    unittest.main()
