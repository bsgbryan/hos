# SPDX-License-Identifier: MIT OR Apache-2.0
"""Bounded serial tests of the actual stripped firmware image in native QEMU."""

import os
import re
import select
import subprocess
import sys
import time


def expect(pattern):
    global pending
    stdout = vm.stdout
    if stdout is None:
        raise RuntimeError('QEMU stdout pipe is unavailable')
    while True:
        match = re.search(pattern, pending)
        if match:
            pending = pending[match.end():]
            return match
        remaining = deadline - time.monotonic()
        if remaining <= 0 or not select.select([stdout], [], [], remaining)[0]:
            raise TimeoutError(f"missing {pattern!r}; remaining output: {pending!r}")
        chunk = os.read(stdout.fileno(), 4096)
        if not chunk:
            raise RuntimeError(f"QEMU exited waiting for {pattern!r}: {pending!r}")
        pending += chunk
        if mode == 'normal' and b'Kernel Panic!' in pending:
            raise RuntimeError(f"unexpected panic: {pending!r}")


_, qemu, machine, image, mode = sys.argv
board, mmio = {
    'raspi3b': (b'3', b'0x3f000000 - 0x4000ffff'),
    'raspi4b': (b'4', b'0xfe000000 - 0xff84ffff'),
}[machine]
pending = b''
deadline = time.monotonic() + 10
with subprocess.Popen([qemu, '-M', machine, '-display', 'none', '-serial', 'stdio',
                       '-kernel', image], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as vm:
    try:
        expect(b'Booting on: Raspberry Pi ' + board)
        elapsed = expect(rb'Kernel init: ([0-9]+) ns').group(1)
        expect(b'Current privilege level: EL1')
        expect(b'MMU, caches and boot stack verified')
        expect(rb'0x00080000 - .*C RO +PX \| Kernel code and RO data')
        expect(mmio + rb'.*Dev RW PXN \| Primary Device MMIO')
        for mask in (b'Debug', b'SError', b'IRQ', b'FIQ'):
            expect(mask + rb': +Masked')
        expect(rb'Architectural timer resolution: [1-9][0-9]* ns')
        expect(b'1: BCM PL011 UART')
        expect(b'2: BCM GPIO')
        if mode == 'normal':
            # Guest counter time, not a wall-clock performance benchmark.
            expect(rb'\[ +0\.[0-9]+\] HOS ready: UART echo\n')
            if vm.stdin is None:
                raise RuntimeError('QEMU stdin pipe is unavailable')
            for sent, echoed in [(b'HOS42', b'HOS42'), (b'\r', b'\n'), (b'!', b'!')]:
                vm.stdin.write(sent)
                vm.stdin.flush()
                expect(b'^' + re.escape(echoed))
        elif mode == 'faults':
            expect(b'Recovered from 8 GiB data abort')
            expect(b'Kernel Panic!')
            expect(b'CPU Exception:')
            expect(rb'ESR_EL1: 0x[0-9a-f]+')
            expect(b'Data Abort; current EL')
            expect(rb'ELR_EL1: 0x[0-9a-f]{16}')
            expect(b'FAR_EL1 0x0000000240000000')
            expect(rb'SPSR_EL1: 0x[0-9a-f]+')
            expect(b'General Purpose Registers:')
            expect(rb'lr: 0x[0-9a-f]{16}')
        else:
            raise ValueError(mode)
        print(f'{machine} {mode}: passed (emulated init: {int(elapsed)} ns)')
    finally:
        vm.terminate()
        try:
            vm.wait(timeout=2)
        except subprocess.TimeoutExpired:
            vm.kill()
