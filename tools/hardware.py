# SPDX-License-Identifier: MIT OR Apache-2.0
"""Opt-in HOS echo checks on a powered Pi 3B+ via a macOS CP2102."""
import fcntl
import os
import plistlib
import random
import re
import select
import subprocess
import sys
import termios
import time
from contextlib import contextmanager

import uart


class Failure(Exception):
    pass


def check_adapter(path):
    if sys.platform != 'darwin' or not re.fullmatch(r'/dev/cu\.usbserial-[\w.-]+', path):
        raise Failure('expected macOS CP2102 callout device; check DEV_SERIAL')
    devices = plistlib.loads(subprocess.check_output(
        ['ioreg', '-r', '-n', 'CP2102 USB to UART Bridge Controller', '-a', '-l'], timeout=4))
    nodes = [d for d in devices if (d.get('idVendor'), d.get('idProduct')) == (0x10c4, 0xea60)]
    while nodes:
        node = nodes.pop()
        if node.get('IOCalloutDevice') == path:
            break
        nodes.extend(node.get('IORegistryEntryChildren', []))
    else:
        raise Failure('CP2102 not found on DEV_SERIAL')
    # TIOCEXCL blocks new opens, not an already running terminal.
    check = subprocess.run(['lsof', '-nP', path, path.replace('/cu.', '/tty.')], capture_output=True, timeout=4)
    if check.returncode != 1 or check.stdout or check.stderr:
        raise Failure('serial port busy or cannot verify availability')


@contextmanager
def receiver(path):
    fd = os.open(path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK | os.O_NOFOLLOW)
    try:
        fcntl.ioctl(fd, termios.TIOCEXCL)
        saved = termios.tcgetattr(fd)
        try:
            uart.configure(fd)
            flags = termios.tcgetattr(fd)
            if flags[0] or flags[1] & termios.OPOST or flags[3] & (termios.ECHO | termios.ICANON):
                raise Failure('raw mode required')
            yield fd
        finally:
            termios.tcsetattr(fd, termios.TCSANOW, saved)
    finally:
        os.close(fd)


def quiet(fd, seconds):
    if select.select([fd], [], [], seconds)[0]:
        raise Failure('unexpected input or disconnect during idle')


def exchange(fd, payload, timeout=1.0):
    start = time.monotonic()
    deadline = start + timeout
    expected = payload.replace(b'\r', b'\n')
    sent = received = 0
    while received < len(expected):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            # Keep the original failure even if bytes surface after the deadline.
            ready = bool(select.select([fd], [], [], 0.25)[0])
            try:
                late = os.read(fd, len(expected) - received + 1)
            except BlockingIOError:
                late = b''
            raise Failure(f'timeout: sent {sent}, received {received} of {len(payload)}; '
                          f'late bytes={len(late)}, readable={ready}, matches remainder={late == expected[received:]}')
        readable, writable, _ = select.select([fd], [fd] if sent < len(payload) else [], [], remaining)
        try:
            if readable:
                data = os.read(fd, len(expected) - received + 1)
                if not data:
                    raise Failure('serial disconnected')
                if received + len(data) > sent or data != expected[received:received+len(data)]:
                    raise Failure(f'echo mismatch in {len(payload)}-byte request after {received} verified bytes')
                received += len(data)
            if writable:
                count = os.write(fd, payload[sent:])
                if not count:
                    raise Failure('serial write failed')
                sent += count
        except BlockingIOError:
            continue
    return time.monotonic() - start


def exercise(fd):
    quiet(fd, 0.25)
    exchange(fd, b'HOS?\r')  # A wire loopback returns CR, not LF.
    rng = random.Random(3321)
    for delay in (0.01, 0.05, 0.25, 1.0):
        quiet(fd, delay)
        exchange(fd, bytes([rng.randrange(33, 127)]))
    for size in (15, 16, 17, 31, 32, 33, 127, 128, 129, 255, 256):
        exchange(fd, rng.randbytes(size))
    exchange(fd, bytes(range(256)))
    quiet(fd, 0.1)
    print('CR control, four idle intervals, eleven boundaries and all byte values passed')
    for size in (1, 16, 32, 128, 256):
        samples = [rng.randbytes(size) for _ in range(210)]
        times = []
        for index, data in enumerate(samples):
            if index == 10:
                start = time.monotonic()
            try:
                duration = exchange(fd, data)
            except Failure as error:
                raise Failure(f'{size} B request {index+1}/210: {error}') from error
            if index >= 10:
                times.append(duration * 1000)
        elapsed = time.monotonic() - start
        times.sort()
        print(f'{size:3} B n=200 min/p50/p95/p99/max ms: '
              + ' '.join(f'{times[i]:.3f}' for i in (0, 99, 189, 197, 199))
              + f'; {200 * size / elapsed / 1024:.2f} KiB/s')
    quiet(fd, 0.25)
    exchange(fd, b'end\r')
    quiet(fd, 0.25)
    print('Post-load echo and final idle passed')


if __name__ == '__main__':
    try:
        port = os.environ.get('HOS_SERIAL', '')
        check_adapter(port)
        with receiver(port) as serial:
            exercise(serial)
    except (Failure, OSError, termios.error, subprocess.SubprocessError, plistlib.InvalidFileException) as error:
        sys.exit(f'HOS hardware: {error}')
