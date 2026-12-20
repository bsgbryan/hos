# SPDX-License-Identifier: MIT OR Apache-2.0
"""Exercise actual Kenney Micro Roguelike scanout, UART and HOSFS across boots."""

import subprocess
import sys
import tempfile
import time
from pathlib import Path

from graphics_boot import display

CREATE = Path(__file__).resolve().parents[1] / 'tools/quest_disk.py'
GOLD = 'ffe478'
CREST = 'ffb570'
EMPTY = '3d6e70'
PAUSED = (651, 588, GOLD)
PLAY = (669, 588, '5dde87')


def visible(screen, *samples):
    deadline = time.monotonic() + 6
    mismatch = 'no scanout received'
    while time.monotonic() < deadline:
        frame = screen()
        for x, y, color in samples:
            offset = (y * 768 + x) * 3
            actual = frame[offset:offset+3].hex()
            if actual != color:
                mismatch = f'wrong scanout at {x},{y}: expected {color}, got {actual}'
                break
        else:
            return frame
        time.sleep(0.02)
    raise RuntimeError(mismatch)


def main(qemu, machine, kernel):
    with tempfile.TemporaryDirectory() as temp:
        disk = Path(temp) / 'quest.img'
        command = [sys.executable, '-B', CREATE, disk]
        subprocess.run(command, check=True, timeout=5)
        blank = disk.read_bytes()
        if len(blank) != 32 << 20 or blank.strip(b'\0') != b'HOS adventure disk v1':
            raise RuntimeError('wrong initial image')
        marker = 128 * 512
        if blank[marker:marker+512] != b'HOS adventure disk v1'.ljust(512, b'\0'):
            raise RuntimeError('wrong marker sector')

        with display(qemu, machine, kernel, disk) as (send, expect, screen):
            initial = visible(screen, (0, 0, 'c2c2d1'), (57, 48, CREST), (57, 69, GOLD),
                              (57, 72, 'ba6156'), (114, 51, GOLD), (195, 48, 'c2c2d1'),
                              (288, 48, 'ba6156'), (18, 597, 'eb564b'), (111, 600, EMPTY),
                                                            (765, 621, '1e2330'), PAUSED)
            send(b'gde')
            visible(screen, (102, 594, GOLD), PLAY)
            send(b'?')
            expect(b'Quest: 3,2 HP 3 KEY FOUND\n')
            send(b'dddde')
            visible(screen, (111, 600, EMPTY), PLAY)
            send(b'dddde')
            visible(screen, (108, 594, 'ffffeb'), PLAY)
            send(b'k')
            expect(b'Quest: 11,2 HP 3 SAVED\n')
            visible(screen, (273, 48, CREST), PAUSED)
            send(b'r')
            deadline = time.monotonic() + 4
            while screen() != initial:
                if time.monotonic() >= deadline:
                    raise RuntimeError('reset did not restore every pixel')
                time.sleep(0.02)

        saved = disk.read_bytes()
        if saved[marker:] != blank[marker:] or b'ADV\x01' not in saved[:marker]:
            raise RuntimeError('save missing or escaped HOSFS')
        duplicate = subprocess.run(command, capture_output=True, timeout=5, check=False)
        if duplicate.returncode != 1 or b'Cannot create adventure disk' not in duplicate.stderr or disk.read_bytes() != saved:
            raise RuntimeError('disk creation did not protect an existing save')

        with display(qemu, machine, kernel, disk) as (send, expect, screen):
            send(b'l')
            expect(b'Quest: 11,2 HP 3 LOADED\n')
            visible(screen, (273, 48, CREST), (108, 594, 'ffffeb'), PAUSED)
            send(b'g' + b'a'*9 + b'e')
            visible(screen, (111, 600, EMPTY), PLAY)
            send(b'?')
            expect(b'Quest: 2,2 HP 3 QUEST COMPLETE\n')
            # Walk south of the chest then far enough east to scroll four tiles.
            send(b'd'*9 + b's')
            visible(screen, (273, 93, GOLD), PLAY)
            send(b'd'*9)
            # The player stays centered while the wall at world x=8 shifts to column 4.
            visible(screen, (405, 81, GOLD), (96, 24, 'c2c2d1'), (96, 120, 'c2c2d1'), PLAY)
            send(b'p?')
            expect(b'Quest: 20,3 HP 3 QUEST COMPLETE\n')
            visible(screen, (393, 72, CREST), PAUSED)
        if disk.read_bytes() != saved:
            raise RuntimeError('load or play wrote to the disk')

        # A bad file checksum must fail without replacing a running expedition.
        broken = bytearray(saved)
        broken[saved.index(b'ADV\x01') + 12] ^= 1
        disk.write_bytes(broken)
        with display(qemu, machine, kernel, disk) as (send, expect, screen):
            send(b'gdssssde')
            visible(screen, (105, 603, '5dde87'), PLAY)
            send(b'ddd' + b's'*12 + b'a')
            visible(screen, (72, 597, EMPTY), PLAY)
            send(b'l')
            expect(b'Quest: 6,18 HP 2 CORRUPT DISK\n')
            visible(screen, (72, 597, EMPTY), (105, 603, '5dde87'), PAUSED)
            send(b'ge')
            visible(screen, (72, 597, 'eb564b'), (111, 600, EMPTY), PLAY)
            send(b'p?')
            expect(b'Quest: 6,18 HP 3 POTION USED\n')
        if disk.read_bytes() != broken:
            raise RuntimeError('failed restore modified the disk')

        for offset in (marker, marker-1):
            damaged = bytearray(blank)
            damaged[offset] ^= 1
            disk.write_bytes(damaged)
            with display(qemu, machine, kernel, disk) as (send, expect, _):
                send(b'k')
                expect(b'Quest: 2,2 HP 3 NOT A QUEST DISK\n')
            if disk.read_bytes() != damaged:
                raise RuntimeError('unsafe write to rejected disk')
        print(f'{machine}: quest, scrolling, reset, damage, healing, cold restore and disk safeguards passed')


if __name__ == '__main__':
    main(*sys.argv[1:])
