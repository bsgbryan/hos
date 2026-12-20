# SPDX-License-Identifier: MIT OR Apache-2.0
# HOS replacement for the tutorial MiniTerm and MiniPush tools and protocol.
# Copyright (c) 2020-2022 Andre Richter <andre.o.richter@gmail.com>
"""HOS serial console and optional chainloader upload (POSIX, Python stdlib)."""

import argparse
import errno
import fcntl
import os
import re
import select
import signal
import struct
import sys
import termios
import time
import tty
from contextlib import contextmanager

BAUD = 921600
TIMEOUT = 10
CHUNK = 512


class ProtocolError(Exception):
    pass


def configure(fd):
    tty.setraw(fd, termios.TCSANOW)
    attrs = termios.tcgetattr(fd)
    attrs[0] = 0
    attrs[2] = termios.CLOCAL | termios.CREAD | termios.CS8
    darwin = sys.platform == 'darwin'
    attrs[4] = attrs[5] = termios.B9600 if darwin else termios.B921600
    termios.tcsetattr(fd, termios.TCSANOW, attrs)
    # Darwin USB drivers require IOSSIOSPEED after the final tcsetattr.
    # A pseudo-terminal has no baud clock and doesn't implement this ioctl.
    if darwin and not re.fullmatch(r'/dev/ttys[0-9]+', os.ttyname(fd)):
        fcntl.ioctl(fd, 0x80085402, struct.pack('@L', BAUD))


@contextmanager
def port(path):
    fd = os.open(path, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        configure(fd)
        yield fd
    finally:
        os.close(fd)


def send(fd, data):
    remaining = memoryview(data)
    while remaining:
        if not select.select([], [fd], [], TIMEOUT)[1]:
            raise ProtocolError('write timed out')
        try:
            n = os.write(fd, remaining)
        except BlockingIOError:
            continue
        if not n:
            raise EOFError('serial disconnected')
        remaining = remaining[n:]


def receive(fd, count, deadline=None):
    while True:
        wait = None if deadline is None else deadline - time.monotonic()
        if (wait is not None and wait <= 0) or not select.select([fd], [], [], wait)[0]:
            raise ProtocolError('chainloader response timed out')
        try:
            data = os.read(fd, count)
        except BlockingIOError:
            continue
        if not data:
            raise EOFError('serial disconnected')
        return data


def header(size):
    if not 0 < size <= 0xffffffff:
        raise ValueError('image size must be 1..4294967295 bytes')
    return struct.pack('<I', size)


def upload(fd, image, output):
    size = os.fstat(image.fileno()).st_size
    request = header(size)
    image.seek(0)
    deadline = None  # Allow unlimited time to power on the board.
    pending = b''
    while True:
        data = pending + receive(fd, 4096, deadline)
        if deadline is None:
            deadline = time.monotonic() + TIMEOUT
        banner, token, _ = data.partition(b'\x03' * 3)
        if token:
            send(output, banner)
            break
        # Keep at most two possible token bytes across read boundaries.
        text = data.rstrip(b'\x03')
        send(output, text)
        pending = data[len(text):]
    send(fd, request)
    deadline = time.monotonic() + TIMEOUT
    for expected in (b'O', b'K'):
        if receive(fd, 1, deadline) != expected:
            raise ProtocolError('expected OK after image size')
    while size:
        block = image.read(min(CHUNK, size))
        if not block:
            raise ValueError('image truncated during transfer')
        send(fd, block)
        size -= len(block)


def console(fd, keyboard, output):
    saved = termios.tcgetattr(keyboard) if os.isatty(keyboard) else None
    try:
        if saved:
            tty.setraw(keyboard, termios.TCSANOW)
        while True:
            ready = select.select([fd, keyboard], [], [])[0]
            if fd in ready:
                data = receive(fd, 4096)
                send(output, data.replace(b'\n', b'\r\n') if os.isatty(output) else data)
            if keyboard in ready:
                data = os.read(keyboard, 4096)
                before, stop, _ = data.partition(b'\x03')
                send(fd, before)
                if stop or not data:
                    return
    finally:
        if saved:
            termios.tcsetattr(keyboard, termios.TCSANOW, saved)


def run(path, image):
    if image:
        header(os.fstat(image.fileno()).st_size)
    while True:
        try:
            with port(path) as fd:
                if image:
                    print('Power on the target now.', file=sys.stderr)
                    upload(fd, image, 1)
                print('Connected. Ctrl-C exits.', file=sys.stderr)
                console(fd, 0, 1)
                return
        except (EOFError, OSError) as error:
            if isinstance(error, OSError) and error.errno not in (
                    errno.ENOENT, errno.EIO, errno.ENXIO, errno.ENODEV):
                raise
            print(f'{path}: {error}; reconnect the adapter (Ctrl-C exits)', file=sys.stderr)
            time.sleep(1)
            while not os.path.exists(path):
                time.sleep(1)


def interrupt(signum, frame):
    raise KeyboardInterrupt


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('device')
    parser.add_argument('image', nargs='?', type=argparse.FileType('rb'))
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, interrupt)
    signal.signal(signal.SIGHUP, interrupt)
    try:
        run(args.device, args.image)
    except KeyboardInterrupt:
        pass
    except (OSError, ValueError, ProtocolError, termios.error) as error:
        sys.exit(f'uart: {error}')
    finally:
        if args.image:
            args.image.close()
