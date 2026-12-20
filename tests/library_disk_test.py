# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run with python3 -B tests/library_disk_test.py -v. Only disposable images."""

import errno
import subprocess
import sys
import tempfile
import tracemalloc
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from tools import library_disk

# Absolute path, kind, logical bytes. Position is the one-based record ID minus one.
SHELVES = [
    ('/Guides', 1, 0),
    ('/Welcome.txt', 2, 192),
    ('/Controls.txt', 3, 193),
    ('/Pixels.bin', 2, 8),
    ('/Archive', 1, 0),
    ('/Empty.txt', 2, 0),
    ('/Maps', 1, 0),
    ('/Guides/Book.txt', 2, 1032),
    ('/Guides/Notes', 1, 0),
    ('/Guides/Notes/Moth.txt', 2, 90),
    ('/Maps/Star.txt', 2, 43),
    ('/Maps/star.txt', 2, 44),
]


def little(data):
    return int.from_bytes(data, 'little')


def fnv(data):
    result = 2166136261
    for byte in data:
        result = (result ^ byte) * 16777619 % (1 << 32)
    return result


class LibraryDisk(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path = Path(folder.name) / 'Night Library.img'

    def cli(self, *args):
        return subprocess.run([sys.executable, library_disk.__file__, *args],
                              capture_output=True, text=True, timeout=10, check=False)

    def test_checksum_vectors(self):
        self.assertEqual(library_disk.checksum(b''), 0x811c9dc5)
        self.assertEqual(library_disk.checksum(b'foobar'), 0xbf9cf968)

    def check_bank(self, image, index):
        bank = image[index * 1024:(index + 1) * 1024]
        self.assertEqual(bank[:8], b'HOSFS\x02\0\0')
        self.assertEqual(little(bank[8:12]), fnv(bank[12:]))
        self.assertEqual(bank[12:16], b'\x80\0\0\0')
        self.assertEqual(little(bank[16:24]), index)
        self.assertEqual(bank[40:64], bytes(24))
        dirs = {0: ''}
        files = {}
        occupied = set()
        for slot, expected in enumerate(SHELVES):
            start = 64 + 32 * slot
            row = bank[start:start + 32]
            kind, parent, lba = row[:3]
            size = little(row[4:6])
            self.assertEqual(row[3:4] + row[6:8], bytes(3))
            name = row[12:].rstrip(b'\0').decode('ascii')
            path = dirs[parent] + '/' + name
            self.assertEqual((path, kind, size), expected)
            if kind == 1:
                dirs[slot + 1] = path
            if not size:
                self.assertEqual((lba, little(row[8:12])), (0, 0))
                continue
            end = lba + (size + 511) // 512
            self.assertGreaterEqual(lba, 4)
            self.assertLessEqual(end, 128)
            self.assertTrue(occupied.isdisjoint(range(lba, end)))
            occupied.update(range(lba, end))
            extent = image[lba * 512:end * 512]
            self.assertEqual(little(row[8:12]), fnv(extent))
            self.assertFalse(any(extent[size:]))
            files[path] = extent[:size]
        self.assertFalse(any(bank[64 + 32 * len(SHELVES):]))
        self.assertEqual(little(bank[24:40]), sum(1 << n for n in occupied))
        self.assertEqual(occupied, set(range(4, 13)))
        return files

    def test_cli_both_banks_and_reader(self):
        result = self.cli(self.path)
        self.assertEqual((result.returncode, result.stderr), (0, ''))
        self.assertEqual(self.path.stat().st_size, 32 << 20)
        with self.path.open('rb') as disk:
            image = disk.read(13 * 512)
            zeros = bytes(1 << 20)
            while chunk := disk.read(len(zeros)):
                self.assertTrue(chunk == zeros[:len(chunk)], 'nonzero unused sectors')
        files = self.check_bank(image, 0)
        self.assertEqual(files, self.check_bank(image, 1))
        self.assertEqual(image[24:1024], image[1048:2048])
        self.assertEqual(files['/Pixels.bin'], bytes.fromhex('42 24 18 db ff 7e 3c 24'))
        self.assertIn(b'UP', files['/Maps/Star.txt'])
        self.assertIn(b'down', files['/Maps/star.txt'])
        self.assertIn(b'Guides/Book.txt', files['/Welcome.txt'])
        for path, data in files.items():
            if path.endswith('.txt'):
                self.assertTrue(all(b == 10 or 32 <= b < 127 for b in data), path)
                self.assertLessEqual(max(map(len, data.splitlines())), 40, path)
        lines = files['/Guides/Book.txt'].splitlines()
        self.assertGreaterEqual(len(lines), 40)
        self.assertEqual(lines[::16], [b'A Lantern for the Index', b'Beneath the desk',
                                      b'Cloud stairs'])
        for key in (b'WASD  Move', b'E     Inspect, then E to open', b'B     Go to parent',
                    b'R     Refresh room', b'A/W   Previous', b'D/S   Next', b'B     Close'):
            self.assertIn(key, files['/Controls.txt'])

    def test_desktop_cli_preserves_library_and_marks_only_sector_128(self):
        plain = self.path.with_suffix('.plain')
        library_disk.create(plain)
        result = self.cli('--desktop', self.path)
        self.assertEqual((result.returncode, result.stderr), (0, ''))
        self.assertEqual(self.path.stat().st_size, 32 << 20)
        with self.path.open('rb') as disk, plain.open('rb') as reference:
            volume = disk.read(128 * 512)
            self.assertEqual(volume, reference.read(128 * 512))
            self.assertEqual(self.check_bank(volume, 0), self.check_bank(volume, 1))
            self.assertEqual(disk.read(512), b'HOS village disk v1'.ljust(512, b'\0'))
            reference.seek(512, 1)
            while chunk := disk.read(1 << 20):
                self.assertTrue(chunk == reference.read(len(chunk)), 'unexpected data after village marker')

    def test_creation_memory_budget(self):
        # A sparse card should cost far less than a full 32 MiB Python buffer.
        for desktop in (False, True):
            with self.subTest(desktop=desktop):
                tracemalloc.start()
                try:
                    library_disk.create(self.path, desktop=desktop)
                    peak = tracemalloc.get_traced_memory()[1]
                finally:
                    tracemalloc.stop()
                self.path.unlink()
                self.assertLess(peak, 1 << 20)

    def test_competing_creators_and_recovery(self):
        def attempt(desktop):
            try:
                library_disk.create(self.path, desktop=desktop)
                return desktop
            except FileExistsError:
                return None

        with ThreadPoolExecutor(max_workers=8) as pool:
            winners = [mode for mode in pool.map(attempt, [False, True] * 32) if mode is not None]
        self.assertEqual(len(winners), 1)
        self.assertEqual(list(self.path.parent.iterdir()), [self.path])
        other = self.path.with_suffix('.new')
        library_disk.create(other, desktop=winners[0])
        with self.path.open('rb') as winner, other.open('rb') as fresh:
            self.assertEqual(winner.read(129 * 512), fresh.read(129 * 512))
            self.assertEqual(winner.seek(0, 2), fresh.seek(0, 2))

    def test_existing_media_and_symlinks(self):
        self.path.write_bytes(b'keep this save')
        link = self.path.with_suffix('.link')
        link.symlink_to(self.path)
        for path in (self.path, link):
            with self.assertRaises(FileExistsError):
                library_disk.create(path)
            for flags in ((), ('--desktop',)):
                with self.subTest(path=path, flags=flags):
                    result = self.cli(*flags, path)
                    self.assertEqual(result.returncode, 1)
                    self.assertIn('Cannot create library disk', result.stderr)
                    self.assertNotIn('Traceback', result.stderr)
                    self.assertEqual(self.path.read_bytes(), b'keep this save')
                    self.assertTrue(link.is_symlink())
        self.path.unlink()
        with self.assertRaises(FileExistsError):
            library_disk.create(link)
        self.assertTrue(link.is_symlink())
        self.assertFalse(self.path.exists())

    def test_failed_publication_and_invalid_arguments(self):
        with patch.object(library_disk.os, 'link', side_effect=OSError(errno.ENOSPC, 'full')):
            with self.assertRaises(OSError) as failure:
                library_disk.create(self.path)
            self.assertEqual(failure.exception.errno, errno.ENOSPC)
        for args in ((), (self.path, 'extra')):
            result = self.cli(*args)
            self.assertEqual(result.returncode, 2)
            self.assertIn('usage:', result.stderr)
            self.assertNotIn('Traceback', result.stderr)
        self.assertEqual(list(self.path.parent.iterdir()), [])
        library_disk.create(self.path)


if __name__ == '__main__':
    unittest.main()
