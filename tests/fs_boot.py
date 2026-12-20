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
            if mode > 10:
                expected = f'HOSFS: cut {mode}\n'.encode()
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0 or not select.select([vm.stdout], [], [], remaining)[0]:
                    raise TimeoutError(f'missing {expected!r}: {serial[-1200:]!r}')
                chunk = os.read(vm.stdout.fileno(), 4096)
                serial.extend(chunk)
                if not chunk or b'Kernel Panic!' in serial:
                    raise RuntimeError(f'boot failed: {serial[-1200:]!r}')
                if serial.endswith(expected):
                    if mode > 10 or expected == b'Z':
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


def checksum(data):
    value = 0x811c9dc5
    for byte in data:
        value = ((value ^ byte) * 0x01000193) & 0xffffffff
    return value.to_bytes(4, 'little')


def legacy():
    header = bytearray(512)
    header[:8] = b'HOSFS\x01\0\0'
    header[64] = 1
    header[76:81] = b'saves'
    header[96:99] = bytes([2, 1, 1])
    header[100:102] = (512).to_bytes(2, 'little')
    data = bytes(range(256)) * 2
    header[104:108] = checksum(data)
    header[108:116] = b'game.bin'
    header[8:12] = checksum(header[12:])
    return header + data + bytes(126 * 512)


def main(qemu, machine, kernel):
    with tempfile.TemporaryDirectory() as temp:
        disk = Path(temp) / 'volume.img'
        with disk.open('xb') as image:
            image.truncate(32 << 20)

        def run(mode, volume=None):
            marker = b'HOSFS v2 disposable QEMU test image'.ljust(511, b'\xa5') + bytes([mode])
            with disk.open('r+b') as image:
                if volume is not None:
                    image.write(volume)
                    image.seek(0)
                before = image.read(128 * 512)
                image.write(marker)
            boot(qemu, machine, kernel, disk, mode)
            with disk.open('rb') as image:
                after = image.read(128 * 512)
                if image.read(512) != marker:
                    raise RuntimeError('write outside the volume')
            if 0 < mode < 10 and before != after:
                raise RuntimeError('mount/read changed the volume')
            return after

        original = run(0)
        payload = bytearray(bytes(range(256)) * 4 + b'\0' + b'\x37' * 512)
        payload[511:514] = b'HOS'
        if original[5120:7168] != payload.ljust(2048, b'\0'):
            raise RuntimeError('unexpected extent data or padding')
        for offset in (0, 1024):
            bank = original[offset:offset+1024]
            if bank[:8] != b'HOSFS\x02\0\0' or bank[8:12] != checksum(bank[12:]):
                raise RuntimeError('invalid v2 directory bank')
        run(1)
        print(f'{machine} HOSFS create, patch, append and cold reopen: passed')
        for mode, offsets in [(2, [65, 1089]), (3, [5120 + 1024]), (4, [1089])]:
            damaged = bytearray(original)
            for index in offsets:
                damaged[index] ^= 1
            run(mode, damaged)
        run(8, legacy())
        print(f'{machine} HOSFS corruption, fallback and read-only v1: passed')
        # Stop the writer after each completed sector of a four-sector append
        # and two-sector directory update. A fresh VM sees no cached state.
        for cut in range(1, 7):
            run(10 + cut, bytes(128 * 512))
            run(5 if cut <= 4 else 6 if cut == 5 else 7)
            print(f'{machine} HOSFS recovery after sector {cut}/6: passed')


if __name__ == '__main__':
    main(*sys.argv[1:])
