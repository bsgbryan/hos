# SPDX-License-Identifier: MIT OR Apache-2.0
"""Bounded serial tests of the actual stripped firmware image in native QEMU."""

import json
import os
import re
import select
import subprocess
import sys
import tempfile
import time
from pathlib import Path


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
        if mode != 'faults' and b'Kernel Panic!' in pending:
            raise RuntimeError(f"unexpected panic: {pending!r}")


_, qemu, machine, image, mode = sys.argv
metadata = json.loads(subprocess.check_output(
    ['cargo', 'metadata', '--locked', '--no-deps', '--format-version=1'],
    cwd=Path(__file__).resolve().parents[1], timeout=10,
))
version = next(pkg['version'] for pkg in metadata['packages'] if pkg['name'] == 'hos')
board, mmio = {
    'raspi3b': (b'3', b'0x3f000000 - 0x4000ffff'),
    'raspi4b': (b'4', b'0xfe000000 - 0xff84ffff'),
}[machine]
trial = mode.startswith('frame_')
stress = mode.startswith('frame_stress')
placed = mode in ('frame_trial', 'frame_stress')
if mode in ('normal', 'uart_trial') or mode.startswith('handoff') or trial:
    raw = Path(image).read_bytes()
    if (b'Frame stress:' in raw) != stress:
        raise RuntimeError('wrong stress selection')
    if (b'Frame trial:' in raw) != trial:
        raise RuntimeError('wrong frame trial selection')
    if trial and len(raw) > 136840 + 65536:
        raise RuntimeError('frame trial exceeds one additional 64 KiB granule')
    if (b'HOS trial: U1 ready' in raw) != (mode == 'uart_trial'):
        raise RuntimeError('wrong UART trial selection')
    for marker in (b'Handoff result:', b'unplaced-reservation', b'Survey: '):
        if (marker in raw) != mode.startswith('handoff'):
            raise RuntimeError(f'wrong diagnostic selection: {marker!r}')
    if mode.startswith('handoff') and len(raw) > 136840 + 65536:
        raise RuntimeError('handoff image exceeds one additional 64 KiB granule')
# A command line appends an unsupported ATAG after a valid RAM record.
boot_args = {
    'memory': ['-dtb', str(Path(image).with_name('memory.dtb'))],
    'fallback': ['-append', 'unsupported-tag'],
}.get({'handoff': 'memory', 'handoff_pool': 'memory', 'handoff_bad': 'fallback'}.get(mode, mode), [])
media = tempfile.TemporaryDirectory()
if trial and mode != 'frame_tags':
    dtb = Path(media.name) / 'trial.dtb'
    subprocess.run(['dtc', '-I', 'dts', '-O', 'dtb', '-o', dtb, 'tests/memory.dts'], check=True, timeout=5)
    pool = '/reserved-memory/linux,cma'
    for kind, node, key, *values in [
        ('x', pool, 'size', '0', '4000000'), ('s', pool, 'compatible', 'shared-dma-pool'),
        ('x', pool, 'phandle', '40'), ('x', pool, 'reusable'), ('x', pool, 'linux,cma-default'),
    ]:
        subprocess.run(['fdtput', '-p', '-t', kind, dtb, node, key, *values], check=True, timeout=5)
    if mode in ('frame_consumer', 'frame_stress_bad'):
        subprocess.run(['fdtput', '-p', '-t', 'x', dtb, '/early', 'memory-region', '40'], check=True, timeout=5)
    if mode == 'frame_fragmented':
        holes = [cell for i in range(1, 16) for cell in ('0', f'{(i << 26) - 1:x}', '0', '1')]
        subprocess.run(['fdtput', '-p', '-t', 'x', dtb, '/reserved-memory/holes', 'reg', *holes], check=True, timeout=5)
    boot_args = ['-dtb', str(dtb)]
disk = Path(media.name) / 'test.img'
sectors = 1 << (23 if mode == 'sdhc' else 16)
marker = sectors.to_bytes(8, 'little') + b'HOS disposable SD fixture'.ljust(504, b'\xa5')
payload = bytes(range(256)) * 2 + bytes([0x92]) * 512
if mode in ('block', 'sdhc'):
    with disk.open('xb') as fixture:
        fixture.write(marker)
        fixture.seek((sectors - 1) * 512)
        fixture.write(b'\x5a' * 512)
    boot_args += ['-drive', f'if=sd,format=raw,file={disk}']
burst = bytes(range(128))
messages = [b'H', b'OS42', b'\r', burst, burst, burst, b'\x80\xff', b'!']
pending = b''
deadline = time.monotonic() + 10
with tempfile.TemporaryDirectory() as trace_dir, subprocess.Popen(
    [qemu, '-M', machine, '-display', 'none', '-serial', 'stdio', '-kernel', image, *boot_args,
     '-d', 'int,in_asm', '-D', str(Path(trace_dir) / 'qemu.log')],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE,
) as vm:
    try:
        expect(b'hos v' + re.escape(version.encode()) + b'\n')
        expect(b'Booting on: Raspberry Pi ' + board)
        elapsed = expect(rb'Kernel init: ([0-9]+) ns').group(1)
        expect(b'Current privilege level: EL1')
        expect(b'MMU, caches and boot stack verified')
        expect(b'SMP: online mask 0xf, worker stacks verified')
        if mode == 'handoff':
            expect(rb'Handoff: x0=0x[0-9a-f]+ kind=FDT declared=[1-9][0-9]* bytes')
            expect(b'Observed RAM base=0x0 bytes=0x3c000000')
            expect(b'Observed reserved base=0x40ffff bytes=0x2')
            expect(rb'Handoff result: accepted cursor=[0-9]+ omitted=0')
        if mode == 'handoff_tags':
            expect(b'Handoff: x0=0x100 kind=ATAG declared=0 bytes')
            expect(rb'Handoff result: accepted cursor=[1-9][0-9]* omitted=0')
        if mode == 'handoff_bad':
            expect(b'Handoff: x0=0x100 kind=ATAG declared=0 bytes')
            expect(rb'Handoff result: legacy-tag cursor=[1-9][0-9]* omitted=0')
        if mode == 'handoff_pool':
            expect(rb'Handoff: x0=0x[0-9a-f]+ kind=FDT declared=[1-9][0-9]* bytes')
            expect(b'Observed reserved base=0x40ffff bytes=0x2')
            expect(b'Unplaced request bytes=0x4000000')
            expect(b'Pool: linux,cma=true shared-dma-pool=true no-map=false reusable=true linux,cma-default=true malformed=false')
            expect(b'Placement: alignment=None windows=0 first=None')
            expect(rb'Bindings: handle=Some\(7\) phandle-fields=1 memory-region-matches=1 bad-cells=false')
            expect(rb'Survey: complete cursor=[1-9][0-9]* unplaced=1')
            expect(rb'Handoff result: unplaced-reservation cursor=[1-9][0-9]* omitted=0')
        source = {'memory': b'FDT', 'handoff': b'FDT', 'fallback': b'none', 'handoff_bad': b'none',
                  'handoff_pool': b'none'}.get(mode, b'ATAG')
        if trial:
            source = b'FDT' if placed else b'none'
        counts = expect(b'Memory: ' + source + rb' \| (\d+) free, (\d+) reserved \(64 KiB frames\) \| guard verified')
        free, reserved = map(int, counts.groups())
        if mode in ('fallback', 'handoff_bad', 'handoff_pool') or (trial and not placed):
            if free or reserved:
                raise RuntimeError('Partial memory inventory published')
        elif not free or reserved < 8 or (mode not in ('memory', 'handoff') and free + reserved != 15360):
            raise RuntimeError(f'Unexpected frame accounting: {free} free, {reserved} reserved')
        expect(rb'0x00080000 - .*C RO +PX \| Kernel code and RO data')
        expect(mmio + rb'.*Dev RW PXN \| Primary Device MMIO')
        expect(rb'Debug: +Masked')
        expect(rb'SError: +Masked')
        expect(rb'IRQ: +Unmasked')
        expect(rb'FIQ: +Masked')
        expect(rb'Architectural timer resolution: [1-9][0-9]* ns')
        expect(b'1: BCM PL011 UART')
        expect(b'2: BCM GPIO')
        if placed:
            record = expect(rb'Frame trial: pool=0x38000000\.\.0x3c000000 kernel-end=(0x[0-9a-f]+) fdt=(0x[0-9a-f]+)')
            end, blob = (int(value, 16) for value in record.groups())
            # Two frames touched by the fixed reservation; QEMU places a small aligned tree.
            if reserved != end // 65536 + 1024 + 2 + int(blob < 0x3c000000):
                raise RuntimeError(f'wrong trial exclusions: {reserved}, end={end:#x}, blob={blob:#x}')
            expect(f'Frame trial: verified frame={end:#x} pool-unmapped write read release reuse'.encode())
            if stress:
                expect(f'Frame stress: begin frames={free}\n'.encode())
                result = expect(f'Frame stress: restored={free} refilled={(free + 1) // 2} peak={free} failures=2 ns='.encode()
                                + rb'([1-9][0-9]*)\n')
                print(f'{machine}: {free} frames restored in {int(result.group(1))} guest ns')
        elif trial:
            reason = {'frame_stress_bad': b'pool-binding', 'frame_consumer': b'pool-binding', 'frame_fragmented': b'pool-no-fit',
                      'frame_tags': b'trial-needs-fdt'}[mode]
            expect(b'Frame trial: rejected ' + reason + rb' \| no writes')
        if mode == 'uart_trial':
            expect(b'HOS trial: U1 ready 128\n')
            for part in [b'\r', bytes(range(1, 64)), bytes(range(64, 127)), b'\xff']:
                if pending or select.select([vm.stdout], [], [], 0.025)[0]:
                    raise RuntimeError('unexpected early report')
                vm.stdin.write(part)
                vm.stdin.flush()
                expect(b'^' + re.escape(part.replace(b'\r', b'\n')))
            summary = expect(rb'^U1(?: [0-9a-f]{8}){18}\n')
            values = [int(n, 16) for n in summary.group().split()[1:]]
            irq, rx, timeout, tx, read, fe, pe, brk, oe, drops, waits, returns, console, io, accepted, stalls, queued, recovered = values
            if (read != 128 or accepted != 128 or any((fe, pe, brk, oe, drops, queued)) or
                    not (irq and rx + timeout and waits == returns and waits and console and io) or
                    max(rx, timeout, tx) > irq or recovered > stalls):
                raise RuntimeError(f'inconsistent U1 snapshot: {values}')
            vm.stdin.write(b'!')
            vm.stdin.flush()
            if pending or select.select([vm.stdout], [], [], 0.05)[0]:
                raise RuntimeError('unexpected output after one-shot trial')
        elif trial or mode in ('normal', 'handoff', 'handoff_bad', 'handoff_pool', 'handoff_tags'):
            # Guest counter time, not a wall-clock performance benchmark.
            expect(rb'\[ +0\.[0-9]+\] HOS ready: UART echo\n')
            if vm.stdin is None or vm.stdout is None:
                raise RuntimeError('QEMU serial pipes are unavailable')
            # Separate single-byte wakeups from bursts, exercising FIFO service,
            # queue wraparound and returning to idle after more than one IRQ.

            for sent in messages:
                time.sleep(0.02)
                vm.stdin.write(sent)
                vm.stdin.flush()
                expect(b'^' + re.escape(sent.replace(b'\r', b'\n')))
            if pending or select.select([vm.stdout], [], [], 0.02)[0]:
                raise RuntimeError('Unexpected extra serial output after echo')
        elif mode in ('block', 'sdhc', 'no_media'):
            expect(b'HOS ready: UART echo\n')
            expect(b'Block: FIFO, pressure, diagnostics and 768 worker transfers verified\n')
            expect(b'Block: SD write and cold read verified\n' if mode != 'no_media'
                   else b'Block: NoMedia verified\n')
            if vm.stdin is None:
                raise RuntimeError('QEMU stdin pipe is unavailable')
            time.sleep(0.02)
            vm.stdin.write(b'Z')
            vm.stdin.flush()
            expect(b'^Z')
        elif mode == 'io':
            expect(b'IO: timer exhaustion and stalled deadline verified\n')
            expect(b'IO: Length, Full and duplicate cancellation verified\n')
            expect(b'HOS ready: UART echo\n')
            expected = b''.join(bytes([c]) * 64 for c in b'ABCDEF') + b'OK\n'
            expect(b'^' + re.escape(expected))
            expect(b'IO: 18 TX interrupts, 387 bytes, callbacks and recovery verified\n')
            if vm.stdin is None or vm.stdout is None:
                raise RuntimeError('QEMU serial pipes are unavailable')
            vm.stdin.write(b'!')
            vm.stdin.flush()
            expect(b'^!')
            if pending or select.select([vm.stdout], [], [], 0.02)[0]:
                raise RuntimeError('Unexpected output after TX recovery')
        elif mode == 'ecs':
            expect(b'HOS ready: UART echo\n')
            expect(b'ECS: deferred replacement, stale ID and full queue verified\n')
            expect(rb'ECS: 399 ticks, 19152 matches, 2396 turns, [1-9][0-9]* counter ticks\n')
            if vm.stdin is None:
                raise RuntimeError('QEMU stdin pipe is unavailable')
            time.sleep(0.02)
            vm.stdin.write(b'E')
            vm.stdin.flush()
            expect(b'^E')
        elif mode == 'channels':
            expect(b'HOS ready: UART echo\n')
            expect(b'Channels: FIFO and full-queue ownership verified')
            # Do not inject a UART wakeup until the workers have woken core 0 themselves.
            expect(b'Channels: remote frame returned to core 0')
            expect(rb'Channels: 1536 worker messages in order, [1-9][0-9]* rejected, [0-9]+ contended\n')
            if vm.stdin is None:
                raise RuntimeError('QEMU stdin pipe is unavailable')
            vm.stdin.write(b'C')
            vm.stdin.flush()
            expect(b'^C')
        elif mode == 'smp':
            expect(b'SMP: three concurrent leases released and jobs resumed')
            expect(b'SMP: targeted relay 0 -> 1 -> 2 -> 3 verified')
            expect(b'HOS ready: UART echo\n')
            if vm.stdin is None:
                raise RuntimeError('QEMU stdin pipe is unavailable')
            vm.stdin.write(b'M')
            vm.stdin.flush()
            expect(b'^M')
        elif mode == 'fallback':
            expect(b'Memory: empty fallback verified')
            expect(b'HOS ready: UART echo\n')
        elif mode == 'memory':
            expect(b'Memory: frame reuse, carveout, pool and arena verified')
            expect(b'HOS ready: UART echo\n')
        elif mode == 'scheduler':
            expect(b'Scheduler: first yields\n')
            expect(b'Scheduler: second runs\n')
            expect(b'Scheduler: send byte while sleeping\n')
            if vm.stdin is None:
                raise RuntimeError('QEMU stdin pipe is unavailable')
            vm.stdin.write(b'S')
            vm.stdin.flush()
            expect(b'^S')
            expect(b'Scheduler: tied wakeups, UART and overrun accounting verified')
            expect(b'HOS ready: UART echo\n')
            vm.stdin.write(b'!')
            vm.stdin.flush()
            expect(b'^!')
        elif mode == 'timers':
            expect(b'Timer: ordered and tied deadlines delivered')
            expect(b'Timer: cancelled and disarmed')
            expect(b'Timer: send byte during sleep')
            if vm.stdin is None:
                raise RuntimeError('QEMU stdin pipe is unavailable')
            time.sleep(0.02)
            vm.stdin.write(b'T')
            vm.stdin.flush()
            timing = expect(rb'Timer: elapsed (\d+) ticks at (\d+) Hz')
            ticks, hz = map(int, timing.groups())
            # Use the guest counter: no early completion, with generous TCG latency tolerance.
            if hz == 0 or not 150 * hz <= 1000 * ticks <= 1150 * hz:
                raise RuntimeError(f'150 ms sleep returned after {ticks} ticks at {hz} Hz')
            print(f'{machine}: 150 ms sleep measured {1000 * ticks / hz:.3f} ms on guest counter')
            expect(b'HOS ready: UART echo\n')
            vm.stdin.write(b'!')
            vm.stdin.flush()
            expect(b'^!')
        elif mode == 'faults':
            expect(b'Recovered from 8 GiB data abort')
            expect(b'Kernel Panic!')
            expect(b'CPU Exception:')
            expect(rb'ESR_EL1: 0x[0-9a-f]+')
            expect(b'Data Abort; current EL')
            expect(rb'ELR_EL1: 0x[0-9a-f]{16}')
            expect(b'FAR_EL1 0x0000000240000000')
            expect(rb'SPSR_EL1: 0x[0-9a-f]+')
            expect(rb'IRQ +\(I\): Unmasked')
            expect(b'General Purpose Registers:')
            expect(rb'lr: 0x[0-9a-f]{16}')
        else:
            raise ValueError(mode)
    finally:
        vm.terminate()
        try:
            vm.wait(timeout=2)
        except subprocess.TimeoutExpired:
            vm.kill()
            vm.wait(timeout=2)
    if mode in ('block', 'sdhc'):
        with disk.open('rb') as fixture:
            if fixture.read(2048) != marker + payload + bytes(512):
                raise RuntimeError('SD image or guard sector mismatch')
            fixture.seek(-512, os.SEEK_END)
            if fixture.read() != b'\x5a' * 512:
                raise RuntimeError('Last sector changed after rejected write')
    media.cleanup()
    if mode in ('normal', 'timers', 'scheduler', 'smp', 'channels', 'io', 'block', 'sdhc', 'no_media', 'ecs'):
        trace = (Path(trace_dir) / 'qemu.log').read_bytes()
        if not re.search(rb'\bwfi\b', trace):
            raise RuntimeError('No WFI in the executed instruction blocks')
        if mode in ('smp', 'channels') and not re.search(rb'\bdsb\s+sy\b', trace):
            raise RuntimeError('Missing full-system barrier in multicore trace')
        irqs = trace.count(b'[IRQ] on CPU 0')
        for core in (1, 2, 3):
            count = trace.count(f'[IRQ] on CPU {core}'.encode())
            expected = {2} if mode == 'smp' else {0}
            if mode == 'io' and core == 2:
                expected = {1}
            if mode in ('block', 'sdhc', 'no_media', 'ecs'):
                expected = {1}
            if mode == 'channels':
                # Core 1 can still be finishing its frame callback when the next job arrives.
                expected = {1, 2} if core == 1 else {1}
            if count not in expected:
                raise RuntimeError(f'Expected {expected} IPIs on CPU {core}, got {count}')
        if mode in ('block', 'sdhc', 'no_media') and not 1 <= irqs <= 769:
            raise RuntimeError(f'Unexpected storage wake count: {irqs}')
        if mode == 'ecs' and not 1 <= irqs <= 385:
            raise RuntimeError(f'Unexpected ECS wake count: {irqs}')
        if mode == 'io' and irqs != 21:
            raise RuntimeError(f'Expected 18 TX, one timer, one remote submission and one RX IRQ, got {irqs}')
        if mode == 'channels' and not 2 <= irqs <= 1538:
            raise RuntimeError(f'Expected remote completions and UART without an IRQ storm, got {irqs}')
        if mode == 'smp' and irqs != 2:
            raise RuntimeError(f'Expected one timer and one UART IRQ on CPU 0, got {irqs}')
        if mode == 'scheduler' and irqs != 3:
            raise RuntimeError(f'Expected one tied deadline and two UART IRQs, got {irqs}')
        # Four one-shot deadlines (including the intermediate alarm) and two UART IRQs.
        if mode == 'timers' and irqs != 6:
            raise RuntimeError(f'Expected six core 0 wakeups, got {irqs}')
        if mode == 'normal' and not len(messages) <= irqs <= 2 * sum(map(len, messages)):
            raise RuntimeError(f'Expected repeated core 0 wakeups without an IRQ storm, got {irqs}')
    print(f'{machine} {mode}: passed (emulated init: {int(elapsed)} ns)')
