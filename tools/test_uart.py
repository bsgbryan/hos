# SPDX-License-Identifier: MIT OR Apache-2.0
"""Native Make and UART checks. No board, USB adapter or Python packages required."""

import os
import select
import struct
import subprocess
import sys
import tempfile
import termios
import time
import unittest
from contextlib import nullcontext
from pathlib import Path
from unittest.mock import patch

import uart
import hardware
from concurrent.futures import ThreadPoolExecutor


def read_exact(fd, size, timeout=3):
    data = bytearray()
    end = time.monotonic() + timeout
    while len(data) < size:
        if not select.select([fd], [], [], max(0, end - time.monotonic()))[0]:
            raise AssertionError(f'timeout at {len(data)}/{size} bytes')
        block = os.read(fd, size - len(data))
        if not block:
            raise AssertionError('unexpected EOF')
        data.extend(block)
    return bytes(data)


class Tools(unittest.TestCase):
    def pair(self):
        master, slave = os.openpty()
        self.addCleanup(os.close, master)
        self.addCleanup(os.close, slave)
        return master, slave

    def start(self, payload=None):
        master, slave = self.pair()
        keyboard, self.console = self.pair()
        self.saved = termios.tcgetattr(self.console)
        cmd = [sys.executable, '-B', 'tools/uart.py', os.ttyname(slave)]
        if payload is not None:
            Path('target').mkdir(exist_ok=True)
            with tempfile.NamedTemporaryFile(dir='target', delete=False) as file:
                self.addCleanup(os.unlink, file.name)
                file.write(payload)
                cmd.append(file.name)
        self.proc = subprocess.Popen(cmd, stdin=self.console, stdout=self.console,
                                     stderr=subprocess.PIPE)
        self.addCleanup(self.proc.__exit__, None, None, None)
        self.addCleanup(self.proc.kill)
        stderr = self.proc.stderr
        if stderr is None:
            self.fail('missing UART diagnostic pipe')
        self.stderr = stderr
        return master, keyboard

    def status(self, message):
        self.assertEqual(read_exact(self.stderr.fileno(), len(message)), message)

    def assert_restored(self):
        actual = termios.tcgetattr(self.console)
        if sys.platform == 'darwin':
            # Darwin marks input pending when switching back to canonical mode.
            actual[3] &= ~termios.PENDIN
        self.assertEqual(actual, self.saved)

    def test_sizes(self):
        for size in (1, 512, 513, 0xffffffff):
            self.assertEqual(uart.header(size), size.to_bytes(4, 'little'))
        for size in (-1, 0, 1 << 32):
            with self.assertRaisesRegex(ValueError, 'image size'):
                uart.header(size)

    def test_partial_writes(self):
        master, slave = self.pair()
        uart.configure(slave)
        write = os.write
        with patch.object(os, 'write', side_effect=lambda fd, data: write(fd, data[:3])):
            uart.send(slave, bytes(range(256)))
        self.assertEqual(read_exact(master, 256), bytes(range(256)))

    def test_raw_and_baud(self):
        _, slave = self.pair()
        uart.configure(slave)
        i, o, c, local, speed, out, _ = termios.tcgetattr(slave)
        self.assertFalse(i or o & termios.OPOST or local & (termios.ICANON | termios.ECHO))
        self.assertEqual(c & termios.CSIZE, termios.CS8)
        self.assertFalse(c & (termios.CSTOPB | termios.PARENB | termios.CRTSCTS))
        if sys.platform == 'darwin':
            with patch('os.ttyname', return_value='/dev/cu.usbserial-123'), patch('fcntl.ioctl') as call:
                uart.configure(slave)
                call.assert_called_once_with(slave, 0x80085402, struct.pack('@Q', 921600))
        else:
            self.assertEqual((speed, out), (termios.B921600, termios.B921600))

    def test_upload_stress_and_console(self):
        payload = bytes(range(256)) * 4096 + b'last'
        board, keyboard = self.start(payload)
        self.status(b'Power on the target now.\n')
        os.write(board, b'\x03\x03reset\x03')
        self.assertEqual(read_exact(keyboard, 7), b'\x03\x03reset')
        os.write(board, b'\x03\x03')
        self.assertEqual(read_exact(board, 4), uart.header(len(payload)))
        os.write(board, b'O')
        self.assertFalse(select.select([board], [], [], 0.03)[0])
        start = time.monotonic()
        os.write(board, b'K')
        received = read_exact(board, len(payload), timeout=5)
        elapsed = time.monotonic() - start
        self.assertLess(elapsed, 5)
        print(f'PTY {len(payload)} bytes in {elapsed:.3f}s ({sys.platform})')
        self.assertEqual(received, payload)
        self.status(b'Connected. Ctrl-C exits.\n')
        os.write(board, b'ready\n')
        self.assertEqual(read_exact(keyboard, 7), b'ready\r\n')
        os.write(keyboard, b'\x00\xff\r\x03ignored')
        self.assertEqual(read_exact(board, 3), b'\x00\xff\r')
        self.assertEqual(self.proc.wait(3), 0)
        self.assert_restored()
        self.assertEqual(self.stderr.read(), b'')

    def test_miniterm_restores_on_signal(self):
        board, keyboard = self.start()
        self.status(b'Connected. Ctrl-C exits.\n')
        os.write(board, b'x')
        self.assertEqual(read_exact(keyboard, 1), b'x')
        self.assertNotEqual(termios.tcgetattr(self.console), self.saved)
        self.proc.terminate()
        self.assertEqual(self.proc.wait(3), 0)
        self.assert_restored()

    def test_bad_ack(self):
        board, _ = self.start(b'image')
        self.status(b'Power on the target now.\n')
        os.write(board, b'\x03' * 3)
        self.assertEqual(read_exact(board, 4), b'\x05\0\0\0')
        os.write(board, b'NO')
        self.assertNotEqual(self.proc.wait(3), 0)
        self.assertEqual(self.stderr.read(), b'uart: expected OK after image size\n')
        self.assertFalse(select.select([board], [], [], 0)[0])

    def test_timeout(self):
        _, slave = self.pair()
        with self.assertRaisesRegex(uart.ProtocolError, 'response timed out'):
            uart.receive(slave, 1, time.monotonic() + .01)

    def test_reconnect(self):
        with patch('uart.port', side_effect=[EOFError('lost'), nullcontext(7)]), \
                patch('uart.console') as console, patch('time.sleep'), patch('sys.stderr'):
            uart.run('/dev/null', None)
            console.assert_called_once_with(7, 0, 1)

    def test_hardware_exchange(self):
        master, slave = self.pair()
        uart.configure(slave)
        os.set_blocking(slave, False)
        with ThreadPoolExecutor(1) as pool:
            for payload, response, error in [(b'A\r', b'A\n', False), (b'A\r', b'A\r', True),
                                               (b'ab', b'ba', True), (b'ab', b'abb', True)]:
                result = pool.submit(hardware.exchange, slave, payload)
                self.assertEqual(read_exact(master, len(payload)), payload)
                os.write(master, response)
                if error:
                    with self.assertRaisesRegex(hardware.Failure, 'echo mismatch'):
                        result.result(timeout=2)
                else:
                    self.assertLess(result.result(timeout=2), 1)
        with self.assertRaisesRegex(hardware.Failure, 'timeout: sent 1, received 0 of 1'):
            hardware.exchange(slave, b'x', 0.05)
        self.assertEqual(read_exact(master, 1), b'x')
        os.write(master, b'!')
        with self.assertRaisesRegex(hardware.Failure, 'unexpected input'):
            hardware.quiet(slave, 1)
        self.assertEqual(read_exact(slave, 1), b'!')
        hardware.quiet(slave, 0.01)

    def test_late_echo_still_fails(self):
        master, slave = self.pair()
        uart.configure(slave)
        os.set_blocking(slave, False)
        with ThreadPoolExecutor(1) as pool:
            result = pool.submit(hardware.exchange, slave, b'abc', 0.1)
            self.assertEqual(read_exact(master, 3), b'abc')
            os.write(master, b'a')
            time.sleep(0.15)
            os.write(master, b'bc')
            with self.assertRaisesRegex(hardware.Failure, 'received 1 of 3; late bytes=2, readable=True, matches remainder=True'):
                result.result(timeout=1)
        hardware.quiet(slave, 0.01)

    def test_hardware_workload(self):
        master, slave = self.pair()
        uart.configure(slave)
        os.set_blocking(slave, False)
        total = 5 + 4 + 15+16+17 + 31+32+33 + 127+128+129 + 255+256 + 256 + 210*(1+16+32+128+256) + 4

        def echo():
            left = total
            while left:
                if not select.select([master], [], [], 3)[0]:
                    raise AssertionError('missing request')
                data = os.read(master, min(13, left))
                self.assertEqual(os.write(master, bytes(10 if b == 13 else b for b in data)), len(data))
                left -= len(data)

        with ThreadPoolExecutor(1) as pool, patch('builtins.print'):
            task = pool.submit(echo)
            hardware.exercise(slave)
            task.result(timeout=4)

    def test_hardware_guards(self):
        with self.assertRaisesRegex(hardware.Failure, 'expected macOS'):
            hardware.check_adapter('/dev/null')
        result = subprocess.run(['make', 'test_hardware', 'BSP=rpi4'], capture_output=True, text=True, timeout=5)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('Physical echo requires BSP=rpi3', result.stderr)

    def test_native_targets(self):
        for bsp, cpu, machine in [('rpi3', 'a53', 'raspi3b'), ('rpi4', 'a72', 'raspi4b')]:
            result = subprocess.run(['make', '-n', 'BSP=' + bsp, 'qemu', 'chainboot', 'miniterm',
                                     'jtagboot', 'openocd', 'gdb', 'gdb-opt0', 'check', 'clippy',
                                     'readelf', 'nm', 'objdump', 'doc'], capture_output=True,
                                    text=True, timeout=10, check=True)
            self.assertEqual(result.stderr, '')
            for fragment in ('cortex-' + cpu, '-M ' + machine, 'bsp_' + bsp, '-C debuginfo=2',
                             '-C opt-level=0', 'cargo doc', 'cargo check', 'cargo clippy',
                             '--headers', '--disassemble', '--print-size', 'openocd '):
                self.assertIn(fragment, result.stdout)
            self.assertEqual(result.stdout.count('tools/uart.py'), 3)
            self.assertNotRegex(result.stdout, 'docker|ruby|rustfilt')

    def test_invalid_board(self):
        result = subprocess.run(['make', '-n', 'BSP=bad'], capture_output=True, text=True, timeout=5, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, '')
        self.assertIn('BSP must be rpi3 or rpi4', result.stderr)


if __name__ == '__main__':
    unittest.main()
