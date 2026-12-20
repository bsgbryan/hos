# SPDX-License-Identifier: MIT OR Apache-2.0
"""Create a new marked, blank QEMU adventure disk. Never replace an existing save."""

import sys
from pathlib import Path


def create(path: Path) -> None:
    with path.open('xb') as disk:
        disk.truncate(32 << 20)
        disk.seek(128 * 512)
        disk.write(b'HOS adventure disk v1')


if __name__ == '__main__':
    try:
        create(Path(sys.argv[1]))
    except (IndexError, OSError) as error:
        raise SystemExit(f'Cannot create adventure disk: {error}') from error
