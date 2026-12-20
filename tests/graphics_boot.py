# SPDX-License-Identifier: MIT OR Apache-2.0
"""Compare actual QEMU scanout with Kenney Micro Roguelike 1.4 (CC0) tiles."""

import hashlib
import json
import os
import select
import socket
import subprocess
import sys
import time
from contextlib import contextmanager
from pathlib import Path

ART = (Path(__file__).resolve().parents[1] / 'src/kenney.bin').read_bytes()
RGB = [ART[i:i+3] if ART[i+3] else None for i in range(10240, len(ART), 4)]
# Reviewed paused control strip, including lettering, divider and pause bars.
LEGEND = '3798bddea78c3d2624137d29b085a1bf6a8466ded8054fe62d93d29159105317'


def world(px, py):
    pixels = [b'\x22\x23\x23'] * (256 * 192)

    def stamp(x, y, tile):
        for i, index in enumerate(ART[64*tile:64*tile+64]):
            color = RGB[index]
            if color is not None:
                pixels[(y + i//8)*256 + x + i%8] = color

    for i in range(32 * 24):
        y, x = divmod(i, 32)
        mixed = (i * 0x9e3779b9) & 0xffffffff
        seed = (mixed ^ (mixed >> 16)) % 97
        if (x == 6 and 1 <= y <= 7) or (y == 12 and 10 <= x <= 17):
            stamp(x*8, y*8, 66 if seed < 32 else 1)
        elif seed < 17:
            stamp(x*8, y*8, 68 if seed < 11 else 69)
    stamp(px, py, 5)
    return b''.join(b''.join(p*3 for p in pixels[i:i+256])*3 for i in range(0, len(pixels), 256))


@contextmanager
def display(qemu, machine, kernel, disk=None, *, snapshot=False):
    image = Path(kernel).resolve().with_name('screen.ppm')

    client, server = socket.socketpair()
    command = [qemu, '-M', machine, '-display', 'none', '-serial', 'stdio', '-kernel', kernel,
               '-chardev', f'socket,id=control,fd={server.fileno()}', '-mon', 'chardev=control,mode=control']
    if disk is not None:
        overlay = 'snapshot=on,' if snapshot else ''
        filename = str(disk).replace(',', ',,')
        command.extend(['-drive', f'if=sd,format=raw,{overlay}file={filename}'])
    log = bytearray()
    with client, server, subprocess.Popen(command, pass_fds=(server.fileno(),), stdin=subprocess.PIPE,
                                         stdout=subprocess.PIPE) as vm, client.makefile('rb') as replies:
        server.close()
        client.settimeout(4)
        try:
            serial, output = vm.stdin, vm.stdout
            if serial is None or output is None:
                raise RuntimeError('missing QEMU serial pipe')
            cursor = 0

            def expect(text):
                nonlocal cursor
                deadline = time.monotonic() + 6
                while (pos := log.find(text, cursor)) < 0:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0 or not select.select([output], [], [], remaining)[0]:
                        raise TimeoutError(f'missing {text!r}: {log[-500:]!r}')
                    chunk = os.read(output.fileno(), 4096)
                    log.extend(chunk)
                    if not chunk or b'Kernel Panic!' in log:
                        raise RuntimeError(log[-500:])
                cursor = pos + len(text)

            def qmp(name, **args):
                client.sendall(json.dumps({'execute': name, 'arguments': args}).encode() + b'\n')
                while True:
                    reply = json.loads(replies.readline())
                    if 'event' not in reply:
                        if 'return' not in reply:
                            raise RuntimeError(reply)
                        return

            def send(keys):
                serial.write(keys)
                serial.flush()

            def screen():
                qmp('screendump', filename=str(image))
                raw = image.read_bytes()
                header = b'P6\n768 624\n255\n'
                if not raw.startswith(header) or len(raw) != len(header) + 768*624*3:
                    raise RuntimeError(f'{machine}: wrong display geometry: {raw[:20]!r}')
                return raw[len(header):]

            if 'QMP' not in json.loads(replies.readline()):
                raise RuntimeError('missing QMP greeting')
            qmp('qmp_capabilities')
            expect(b'HOS ready: UART echo\n')
            yield send, expect, screen
        finally:
            vm.terminate()
            try:
                log.extend(vm.communicate(timeout=2)[0])
            except subprocess.TimeoutExpired:
                vm.kill()
                log.extend(vm.communicate(timeout=2)[0])
            if b'Kernel Panic!' in log or b'Framebuffer: 768x624 RGB32' not in log:
                raise RuntimeError(log[-1500:])


def main(qemu, machine, kernel):
    with display(qemu, machine, kernel) as (send, _, screen):
        def check(x, y, playing=False):
            expected = world(x, y)
            deadline = time.monotonic() + 4
            while time.monotonic() < deadline:
                frame = screen()
                hud = frame[len(expected):]
                if frame.startswith(expected):
                    if playing:
                        offset = ((200-192)*768 + 5)*9
                        if hud[offset:offset+3] == b'\x5d\xde\x87':
                            return
                    elif hashlib.sha256(hud).hexdigest() == LEGEND:
                        return
                time.sleep(0.02)
            raise RuntimeError(f'{machine}: wrong scanout at {x},{y} playing={playing}')

        check(16, 16)
        send(b'gd')
        check(22, 16, True)
        send(b'dddddddd')
        check(40, 16, True)  # Wall begins at x=48, player is eight pixels wide.
        send(b'p')
        check(40, 16)
        send(b'r')
        check(16, 16)
        send(b'gwwwwaaaa')
        check(0, 0, True)
        send(b'r')
        check(16, 16)
        print(f'{machine}: RGB scanout, controls, collision, edges and reset passed')


if __name__ == '__main__':
    main(*sys.argv[1:])
