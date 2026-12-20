# SPDX-License-Identifier: MIT OR Apache-2.0
"""Run after make test BSP=rpi3 (or rpi4): python3 tests/boot_entry.py rpi3."""

import struct
import subprocess
import sys
import unittest
from pathlib import Path

LOAD = 0x80000
PAGE = 65536


class Entry(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        elf = 'target/aarch64-unknown-none-softfloat/release/kernel'
        nm = subprocess.check_output(['rust-nm', '--defined-only', elf], text=True, timeout=10)
        cls.sym = {addr_name[2]: int(addr_name[0], 16) for line in nm.splitlines()
                   if len(addr_name := line.split(maxsplit=2)) == 3}
        cls.image = Path('kernel8.img').read_bytes()

    def test_integration_firmware_stack_table_and_zero_range(self):
        s = self.sym
        self.assertEqual(s['_start'], LOAD)
        self.assertEqual(s['__boot_core_stack_start'], PAGE)
        self.assertEqual(s['__boot_core_stack_end_exclusive'], LOAD)
        self.assertEqual(struct.unpack_from('<Q', self.image, s['BOOT_CORE_ID'] - LOAD), (0,))
        base = s['__worker_base']
        self.assertEqual(base % PAGE, 0)
        self.assertEqual(struct.unpack_from('<4Q', self.image, s['__stack_tops'] - LOAD),
                         (LOAD, base + 2*PAGE, base + 4*PAGE, base + 6*PAGE))
        self.assertEqual(s['__kernel_end'], base + 6*PAGE)
        start, end = s['__bss_start'], s['__bss_end_exclusive']
        self.assertLessEqual(LOAD + len(self.image), start)
        self.assertLess(start, end)
        self.assertEqual((start | end) & 15, 0)
        self.assertLessEqual(end, base)

    def test_vector_routing_and_instruction_budget(self):
        # A64 encodings from Arm DDI 0487. Bound executable instructions,
        # excluding Rust dispatch, not emulator wall time or vector padding.
        self.assertLessEqual(self.sym['__stack_tops'] + 32 - LOAD, 256)
        vectors = self.sym['__exception_vector_table_start']
        self.assertEqual(vectors % 2048, 0)
        targets = set()
        for slot in range(16):
            pc = vectors + slot * 128
            first, tag, branch = struct.unpack_from('<3I', self.image, pc - LOAD)
            if slot % 4 == 2:
                self.assertEqual((first, tag), (0xd503205f, 0x17ffffff))  # WFE; B -4
                continue
            self.assertEqual(first, 0xa9af07e0)  # STP x0,x1,[sp,#-272]!
            self.assertEqual(tag, 0xd2800001 | slot << 5)
            self.assertEqual(branch >> 26, 5)
            targets.add(pc + 8 + 4 * (branch & 0x3ffffff))  # forward B
        self.assertEqual(len(targets), 1)
        target = targets.pop()
        self.assertTrue(vectors + 2048 <= target < self.sym['__code_end_exclusive'])
        # At most 48 instructions including the three in the originating slot.
        words = struct.unpack_from('<45I', self.image, target - LOAD)
        stop = words.index(0xd69f03e0)  # ERET
        self.assertEqual(words[stop - 1], 0xa8d107e0)  # LDP x0,x1,[sp],#272
        for reg in range(2, 30, 2):
            # Signed offset in 8-byte units equals the register index.
            pair = (reg << 15) | ((reg + 1) << 10) | (31 << 5) | reg
            self.assertIn(0xa9000000 | pair, words[:stop])
            self.assertIn(0xa9400000 | pair, words[:stop])

    def test_stress_repeated_recovery_then_fatal_diagnostic(self):
        # Each fresh boot must survive 2048 frame round trips, then report
        # the distinct fatal FAR, ELR, saved IRQ state and register dump.
        image = f'target/exception-test/{board}/kernel8.img'
        for attempt in range(3):
            with self.subTest(attempt=attempt):
                subprocess.run([sys.executable, 'tests/boot.py', qemu,
                                machine, image, 'faults'], check=True, timeout=20)


if __name__ == '__main__':
    board = sys.argv.pop(1)
    qemu = sys.argv.pop(1) if len(sys.argv) > 1 else 'qemu-system-aarch64'
    machine = {'rpi3': 'raspi3b', 'rpi4': 'raspi4b'}[board]
    unittest.main(verbosity=2)
