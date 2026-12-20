# SPDX-License-Identifier: MIT OR Apache-2.0
"""Build a new 32 MiB HOSFS v2 library for QEMU. Never replace a disk."""

import argparse
import os
import struct
import tempfile
from pathlib import Path

WELCOME = b"""Welcome to the HOS Night Library!

Please wipe your boots. The stars
on the carpet are real.

Start with Guides/Book.txt.
The moth at the desk knows the way.

No late fees. Just bring a story."""

CONTROLS = b"""HOS Library | Desk copy

In the room
WASD  Move
E     Inspect, then E to open
B     Go to parent directory
R     Refresh room

In the reader
A/W   Previous page
D/S   Next page
B     Close book"""

BOOK = b"""A Lantern for the Index
By Pip, the library moth

One wet night a star came in
and asked for a book on flying.
I gave it my very best one.
It ate the cover.

'Oh,' I said. 'A young star.'
I found a smaller book.
It ate that, too.

By dawn it had eaten the shelf.
I put up a little sign:
PLEASE DO NOT FEED THE LIGHT.
Then the lights went out.
Beneath the desk

I found the star asleep inside
my old brass reading lamp.
Its belly glowed with tiny words.

I turned the wick a little.
A sentence slid across the wall.
I turned it back.
The sentence slid back, too.

All night I read by starlight.
All morning I repaired the shelf.
At noon the star woke up.

'How do I get home?' it asked.
Cloud stairs

We climbed the atlas to the roof.
I opened the book of weather
and folded down a corner.
A staircase of clouds fell out.

The star took one small step,
then another, then a hundred.
Halfway up it learned to fly.

Now when I need a bedtime story
I turn the wick of my old lamp.
Somewhere high above the roof,
a friend turns the page."""

# One byte per row, most significant pixel on the left: a moth with antennae.
PIXELS = bytes.fromhex('42 24 18 db ff 7e 3c 24')

DIRECTORY, FILE, SEALED = 1, 2, 3
# Slot order is also shelf order. Parents precede their children here.
LIBRARY = (
    ('Guides', DIRECTORY, b''),
    ('Welcome.txt', FILE, WELCOME),
    ('Controls.txt', SEALED, CONTROLS),
    ('Pixels.bin', FILE, PIXELS),
    ('Archive', DIRECTORY, b''),
    ('Empty.txt', FILE, b''),
    ('Maps', DIRECTORY, b''),
    ('Guides/Book.txt', FILE, BOOK),
    ('Guides/Notes', DIRECTORY, b''),
    ('Guides/Notes/Moth.txt', FILE,
     b'Pip reads Pixels.bin as eight rows.\nLight the high bit on the left.\nCan you see his wings?'),
    ('Maps/Star.txt', FILE, b'Star route: UP\nDesk -> Atlas -> Roof -> Sky'),
    ('Maps/star.txt', FILE, b'star route: down\nSky -> Roof -> Lamp -> Desk'),
)


def checksum(data):
    value = 0x811c9dc5
    for byte in data:
        value = ((value ^ byte) * 0x01000193) & 0xffffffff
    return value


def _volume():
    # src/fs/native.rs: two 1024-byte banks share the same padded extents.
    volume = bytearray(2048)
    bank = bytearray(1024)
    bank[:8] = b'HOSFS\x02\0\0'
    bank[12] = 128  # SD sector limit, not the physical card capacity
    directories = {'': 0}
    used = 0
    for slot, (path, kind, data) in enumerate(LIBRARY):
        parent, _, name = path.rpartition('/')
        if kind == DIRECTORY:
            directories[path] = slot + 1
        lba = digest = 0
        if data:
            lba = len(volume) // 512
            padded = data + bytes(-len(data) % 512)
            used |= ((1 << (len(padded) // 512)) - 1) << lba
            digest = checksum(padded)
            volume.extend(padded)
        struct.pack_into('<BBBxH2xI20s', bank, 64 + slot * 32, kind, directories[parent],
                         lba, len(data), digest, name.encode('ascii'))

    bank[24:40] = used.to_bytes(16, 'little')
    for generation in (0, 1):
        struct.pack_into('<Q', bank, 16, generation)
        struct.pack_into('<I', bank, 8, checksum(bank[12:]))
        start = generation * 1024
        volume[start:start + 1024] = bank
    return volume


def create(path: Path, *, desktop=False) -> None:
    # Publish only a completed image. Unlike rename, link fails atomically
    # if another creator won the race (including a dangling symlink).
    with tempfile.NamedTemporaryFile(dir=path.parent) as disk:
        disk.write(_volume())
        if desktop:
            # Outside the filesystem, distinct from the blank quest disk marker.
            disk.seek(128 * 512)
            disk.write(b'HOS village disk v1')
        disk.truncate(32 << 20)
        disk.flush()
        os.link(disk.name, path)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('path', type=Path, metavar='PATH')
    parser.add_argument('--desktop', action='store_true', help='mark for shared village checkpoints')
    args = parser.parse_args()
    try:
        create(args.path, desktop=args.desktop)
    except OSError as error:
        parser.exit(1, f'Cannot create library disk {args.path}: {error.strerror}\n')
