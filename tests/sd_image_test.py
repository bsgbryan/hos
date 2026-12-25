# SPDX-License-Identifier: MIT OR Apache-2.0
"""Independent checks for the one supported HOS development disk layout."""
import hashlib
import json
import os
import struct
import subprocess
import sys
import tempfile
import time
import unittest
from contextlib import chdir
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import sd_image as sd


def extract(test, image):
    def word(offset):
        return struct.unpack_from('<I', image, offset)[0]

    test.assertEqual(len(image), 64 << 20)
    test.assertEqual(image[510:512], b'\x55\xaa')
    test.assertEqual((image[450], word(454), word(458)), (12, 2048, 129024))
    test.assertFalse(any(image[462:510]))
    boot = 1 << 20
    test.assertEqual(image[boot:boot+1024], image[boot+3072:boot+4096])
    test.assertEqual(image[boot+510:boot+512], b'\x55\xaa')
    test.assertEqual(struct.unpack_from('<HBHB', image, boot+11), (512, 1, 32, 2))
    test.assertEqual(struct.unpack_from('<III', image, boot+28), (2048, 129024, 1024))
    test.assertEqual(word(boot+44), 2)
    fat = boot + 32 * 512
    base = fat + 2 * 1024 * 512
    test.assertEqual(image[fat:fat+524288], image[fat+524288:base])
    clusters = (len(image) - base) // 512
    test.assertGreaterEqual(clusters, 65525)
    used = set()

    def chain(c):
        data = bytearray()
        while c < 0xffffff8:
            test.assertTrue(2 <= c < clusters + 2 and c not in used, 'bad cluster chain')
            used.add(c)
            start = base + (c-2)*512
            data.extend(image[start:start+512])
            c = word(fat + c*4) & 0xfffffff
        return data

    files = {}
    for prefix, c in [('', 2), ('overlays/', 3)]:
        folder = chain(c)
        long = b''
        for pos in range(0, len(folder), 32):
            row = bytes(folder[pos:pos+32])
            if not row[0]:
                break
            if row[11] == 15:
                long = row[1:11] + row[14:26] + row[28:32] + long
                continue
            first = int.from_bytes(row[20:22], 'little') * 65536 + int.from_bytes(row[26:28], 'little')
            if row[11] == 16:
                test.assertEqual(first, {b'OVERLAYS': 3, b'.': 3, b'..': 0}[row[:11].strip()])
                continue
            name = long.decode('utf-16le').split('\0')[0] if long else (
                row[:8].strip() + b'.' + row[8:11].strip()).decode().lower()
            long = b''
            size = int.from_bytes(row[28:], 'little')
            payload = chain(first)
            test.assertEqual(len(payload), (size+511)//512*512)
            test.assertNotIn(prefix+name, files)
            files[prefix+name] = payload[:size]
    test.assertEqual(word(boot+512+488), clusters-len(used))
    test.assertEqual(set(files), {'bootcode.bin', 'start.elf', 'fixup.dat', 'config.txt', 'kernel8.img',
                                 'bcm2710-rpi-3-b-plus.dtb', 'overlays/disable-bt.dtbo'})
    test.assertEqual(files['config.txt'].splitlines(), [b'arm_64bit=1', b'kernel=kernel8.img', b'enable_uart=1',
                                                      b'init_uart_clock=48000000', b'dtoverlay=disable-bt'])
    return files


class Image(unittest.TestCase):
    def setUp(self):
        self.inputs = {key: key.encode() * 50 for key in sd.PINS}

    def test_repeated_builds_and_bounds(self):
        for size in (0, 4194305):
            with self.assertRaisesRegex(ValueError, 'echo kernel'):
                sd.disk(self.inputs, bytes(size))
        start = time.monotonic()
        for size in (1, 511, 512, 513, 4194304, 1):
            kernel = b'x' * size
            files = extract(self, sd.disk(self.inputs, kernel))
            self.assertEqual(files.pop('kernel8.img'), kernel)
            files.pop('config.txt')
            for name, data in files.items():
                self.assertEqual(data, self.inputs[name])
        elapsed = time.monotonic()-start
        print(f'Six disposable images assembled and inspected in {elapsed:.3f}s')
        self.assertLess(elapsed, 10)

    def test_corrupt_chain_and_geometry(self):
        image = sd.disk(self.inputs, b'x')
        image[450] = 0
        with self.assertRaises(AssertionError):
            extract(self, image)
        image[450] = 12
        for sector in (2080, 3104):
            struct.pack_into('<I', image, sector*512+16, 4)
        with self.assertRaisesRegex(AssertionError, 'bad cluster chain'):
            extract(self, image)

    def test_cache_and_recovery(self):
        pins = {k: hashlib.sha256(v).hexdigest() for k, v in self.inputs.items()}
        with tempfile.TemporaryDirectory() as tmp, chdir(tmp), patch.object(sd, 'PINS', pins), \
                patch('urllib.request.urlopen') as network:
            with self.assertRaisesRegex(ValueError, 'missing bootcode.bin'):
                sd.firmware(False)
            network.assert_not_called()
            response = network.return_value.__enter__.return_value
            response.read.side_effect = [b'bad', *self.inputs.values()]
            with self.assertRaisesRegex(ValueError, 'wrong SHA-256'):
                sd.firmware(True)
            self.assertEqual(sd.firmware(True), self.inputs)
            self.assertEqual(sd.firmware(False), self.inputs)
            self.assertEqual(network.call_count, len(pins)+1)
            (Path('target/firmware') / sd.REV / sd.DTB).write_bytes(b'truncated')
            with self.assertRaisesRegex(ValueError, 'wrong SHA-256'):
                sd.firmware(False)

    def test_refuse_links_and_changed_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            link = out / 'link'
            link.symlink_to(out)
            with self.assertRaisesRegex(ValueError, 'linked directory'):
                sd.directory(link / 'child')
            path = sd.publish(out, self.inputs, b'kernel')
            self.assertEqual(path, sd.publish(out, self.inputs, b'kernel'))
            path.unlink()
            path.symlink_to(Path(tmp) / 'absent')
            with self.assertRaisesRegex(ValueError, 'invalid output'):
                sd.publish(out, self.inputs, b'kernel')
            self.assertFalse(path.exists())

    def test_frame_bundle_reuse_and_recovery(self):
        kernel = b'Frame trial:'
        with tempfile.TemporaryDirectory() as tmp:
            start = time.monotonic()
            for _ in range(3):
                path = sd.publish(Path(tmp), self.inputs, kernel, 'frame_trial')
                self.assertEqual(path.name, 'hos-rpi3-frame_trial.img')
                self.assertEqual(extract(self, path.read_bytes())['kernel8.img'], kernel)
                with self.assertRaisesRegex(ValueError, 'kernel does not match'):
                    sd.publish(Path(tmp), self.inputs, kernel, 'echo')
            self.assertLess(time.monotonic() - start, 10)

    def test_mode_mismatch_before_disk_creation(self):
        for mode, payload in [('handoff', b'echo'), ('uart_trial', b'Handoff result:'),
                              ('frame_stress', b'Frame trial:'), ('frame_stress', b'Frame stress:'),
                              ('frame_trial', b'Frame trial: Frame stress:'), ('echo', b'Frame stress:'),
                              ('frame_trial', b'echo'), ('echo', b'Frame trial:'),
                              ('frame_trial', b'Frame trial: Handoff result:'),
                              ('echo', b'HOS trial: U1 ready'), ('echo', b'Handoff result:')]:
            with self.assertRaisesRegex(ValueError, 'kernel does not match'):
                sd.publish(None, self.inputs, payload, mode)
        with self.assertRaisesRegex(ValueError, 'unknown Pi 3B'):
            sd.destination('../other')

    def test_board_diagnostic(self):
        for target in ('sd_image', 'prepare_firmware', 'sd_handoff', 'sd_uart_trial', 'sd_frame_trial', 'sd_frame_stress', 'test_sd_diagnostics'):
            result = subprocess.run(['make', target, 'BSP=rpi4'], capture_output=True, text=True, timeout=10)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('SD development image requires BSP=rpi3 (3B+ only)', result.stderr)


def integration(mode='echo'):
    test = unittest.TestCase()
    inputs = sd.firmware(False)
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        kernel = sd.build_kernel(folder, mode)
        path = sd.publish(sd.destination(mode), inputs, kernel, mode)
        expected = 'hos-rpi3.img' if mode == 'echo' else f'hos-rpi3-{mode}.img'
        test.assertEqual(path.name, expected)
        image = path.read_bytes()
        files = extract(test, image)
        test.assertEqual(files['kernel8.img'], kernel)
        for name, data in inputs.items():
            if name in files:
                test.assertEqual(files[name], data)
            else:
                test.assertEqual((path.parent / 'notices' / name).read_bytes(), data)
        sha = hashlib.sha256(image).hexdigest()
        manifest = json.loads((path.parent / 'manifest.json').read_text())
        test.assertEqual(manifest['image'], sha)
        test.assertEqual(manifest.get('mode', 'echo'), mode)
        test.assertEqual(manifest['kernel'], hashlib.sha256(files['kernel8.img']).hexdigest())
        test.assertEqual((path.parent / (expected + '.sha256')).read_text(), f'{sha}  {expected}\n')
        extracted = folder / 'extracted.img'
        extracted.write_bytes(files['kernel8.img'])
        subprocess.run([sys.executable, '-B', 'tests/boot.py', os.environ.get('QEMU_BINARY', 'qemu-system-aarch64'),
                        'raspi3b', extracted, {'echo': 'normal', 'handoff': 'handoff_tags',
                                              'uart_trial': 'uart_trial', 'frame_trial': 'frame_trial',
                                              'frame_stress': 'frame_stress'}[mode]], check=True, timeout=30)
        print('Verified contents and emulated extracted kernel:', path)


if __name__ == '__main__':
    if sys.argv[1:] == ['--diagnostics']:
        integration('handoff')
        integration('uart_trial')
        integration('frame_trial')
        integration('frame_stress')
    elif sys.argv[1:] == ['--integration']:
        integration()
    else:
        unittest.main()
