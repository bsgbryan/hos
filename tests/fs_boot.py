# SPDX-License-Identifier: MIT OR Apache-2.0
"""Cold-boot the same disposable SD volume; never accept an external disk path."""

import os
import select
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def boot(qemu, machine, kernel, disk, mode):
    command = [qemu, '-M', machine, '-display', 'none', '-serial', 'stdio', '-kernel', kernel,
               '-drive', f'if=sd,format=raw,file={disk}']
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as vm:
        try:
            if vm.stdin is None or vm.stdout is None:
                raise RuntimeError('missing serial pipes')
            deadline = time.monotonic() + 10
            serial = bytearray()
            expected = f'HOSFS: scenario {mode} verified\n'.encode()
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0 or not select.select([vm.stdout], [], [], remaining)[0]:
                    raise TimeoutError(f'missing {expected!r}: {serial[-1200:]!r}')
                chunk = os.read(vm.stdout.fileno(), 4096)
                serial.extend(chunk)
                if not chunk or b'Kernel Panic!' in serial:
                    raise RuntimeError(f'boot failed: {serial[-1200:]!r}')
                if serial.endswith(expected):
                    if expected == b'Z':
                        break
                    time.sleep(0.02)
                    vm.stdin.write(b'Z')
                    vm.stdin.flush()
                    expected = b'Z'
        finally:
            vm.terminate()
            try:
                vm.wait(timeout=2)
            except subprocess.TimeoutExpired:
                vm.kill()
                vm.wait(timeout=2)


def main(qemu, machine, kernel):
    with tempfile.TemporaryDirectory() as temp:
        disk = Path(temp) / 'volume.img'
        with disk.open('xb') as image:
            image.truncate(32 << 20)
        original = bytes(16 * 512)
        for mode, name in enumerate(('create', 'reopen', 'bad metadata', 'bad data')):
            volume = bytearray(original)
            if mode == 2:
                volume[65] ^= 1
            if mode == 3:
                volume[512] ^= 1
            marker = b'HOSFS disposable QEMU test image'.ljust(511, b'\xa5') + bytes([mode])
            with disk.open('r+b') as image:
                if mode >= 2:
                    image.write(volume)
                image.seek(16 * 512)
                image.write(marker)
            boot(qemu, machine, kernel, disk, mode)
            with disk.open('rb') as image:
                after = image.read(16 * 512)
                if image.read(512) != marker:
                    raise RuntimeError('write outside the volume')
            if mode == 0:
                if after[:8] != b'HOSFS\x01\0\0' or after[512:] != bytes(range(256))*2 + bytes(14*512):
                    raise RuntimeError('unexpected HOSFS disk layout or payload')
                original = after
            elif after != volume:
                raise RuntimeError('mount/read changed the volume')
            print(f'{machine} HOSFS {name}: passed')


if __name__ == '__main__':
    main(*sys.argv[1:])
