# SPDX-License-Identifier: MIT OR Apache-2.0
"""Drive the guest's UART, scheduler and HOSFS in two independent QEMU boots."""

import os
import select
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def boot(qemu, machine, kernel, disk, load):
    command = [qemu, '-M', machine, '-display', 'none', '-serial', 'stdio', '-kernel', kernel,
               '-drive', f'if=sd,format=raw,file={disk}']
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as vm:
        try:
            tx, rx = vm.stdin, vm.stdout
            if tx is None or rx is None:
                raise RuntimeError('missing serial pipes')
            pending = bytearray()
            deadline = time.monotonic() + 10

            def expect(text):
                while text not in pending:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0 or not select.select([rx], [], [], remaining)[0]:
                        raise TimeoutError(f'missing {text!r}: {pending[-1000:]!r}')
                    chunk = os.read(rx.fileno(), 4096)
                    pending.extend(chunk)
                    if not chunk or b'Kernel Panic!' in pending:
                        raise RuntimeError(f'simulation boot failed: {pending[-1000:]!r}')
                del pending[:pending.index(text) + len(text)]

            def send(keys):
                tx.write(keys)
                tx.flush()

            expect(b'HOS ready: UART echo\n')
            if load:
                expect(b'Sim: restored and continued\n')
                send(b'?')
                expect(b'Sim: 9 1088,512 lost 0\n')
            else:
                expect(b'Sim: fixture ready\n')
                send(b'g')
                expect(b'Simulation paused: alarm unavailable\n')
                send(b'wwprddddddddg')
                expect(b'Sim: replay and save verified\n')
                send(b'p?')
                expect(b'Sim: 8 1280,512 lost 0\n')
                time.sleep(0.06)
                send(b'?')
                expect(b'Sim: 8 1280,512 lost 0\n')
                send(b'a' * 16)
                expect(b'a' * 16)
                send(b'd')
                expect(b'Sim: 8 1280,512 lost 1\n')
                send(b'r?')
                expect(b'Sim: 0 512,512 lost 1\n')
            send(b'Z')
            expect(b'Z')
        finally:
            vm.terminate()
            try:
                vm.wait(timeout=2)
            except subprocess.TimeoutExpired:
                vm.kill()
                vm.wait(timeout=2)


def main(qemu, machine, kernel):
    with tempfile.TemporaryDirectory() as temp:
        disk = Path(temp) / 'sim.img'
        with disk.open('xb') as image:
            image.truncate(32 << 20)
        for load in (False, True):
            marker = b'HOS disposable simulation test'.ljust(511, b'\xa5') + bytes([load])
            with disk.open('r+b') as image:
                before = image.read(128 * 512)
                image.write(marker)
            boot(qemu, machine, kernel, disk, load)
            with disk.open('rb') as image:
                after = image.read(128 * 512)
                if image.read(512) != marker or (load and before != after):
                    raise RuntimeError('unexpected simulation disk write')
                if after[2048:2052] != b'SIM\x01':
                    raise RuntimeError('missing simulation record')
            print(f'{machine} simulation {"restore" if load else "play/replay/save"}: passed')


if __name__ == '__main__':
    main(*sys.argv[1:])
