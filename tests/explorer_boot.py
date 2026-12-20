# SPDX-License-Identifier: MIT OR Apache-2.0
"""Drive HOSFS through UART and compare real QEMU scanout, never host-rendered substitutes."""

import hashlib
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from graphics_boot import display

# Full 768x624 RGB frames, including the Kenney Micro Roguelike (CC0) player.
# These deliberately cover header, case-sensitive metadata, viewer and footer.
FRAMES = {
    'root': '7acdda7bdae0a8d986356367df838e307465b623670e11e829bc124f2c3dfa1e',
    'menu': '75223df15c82555152d85c0a3b50c18046840dfdb7af17625693aaf58b09e00a',
    'guides': 'c255ee9d4cb2ea48e9d9b2ed73c6e4ff8f5fcaf091043581a286f74e6be997c2',
    'page1': 'bd69f14a4844bfc74103c2d815a99c7f0dde16058833e65f1ead3a3f2b7858b5',
    'page2': '42f075c92f4d632a5f5fdfe77c2f83c1e448496718d54d2b1800c4034032ad7d',
    'page3': '374d9b6ac0323617e8d0f4df643987e43d6ff7cc736d3d3d8eba02ff75f02a9a',
    'notes': '233a61e30f0f8717948f65d56c3602fcd033cebb50eae56142244c247de716ee',
    'moth': '2f61408f946c4ab56f775c317eb4140c5ee9b4a024878183dbd6e6e70156163f',
    'welcome': '3713f01a3d2cab14da42395e8e6edc8cf70631ba81ce4a11ed276460e0a38e84',
    'sealed': '855c1f0cb3f0fa664a66849d1fdad1e98eec75e8603b390ff6456c7d17a531fa',
    'binary': '606dab148885826ad9fb8827d96375e6a4882610ef3f242f2d1f03c8cc50aaea',
    'archive': '3b05f9f030541a2eb6a40ca6f043921baaee05331f2e7b4ed3a56629cc98ee49',
    'parent': '327c5b75d883c391f134364bddc05ef7e7b7e6c47732a440c3cfb0ac3238a29b',
    'empty': '9ced150880a5cb4c21cef514b1c368f70c48366023208a6753282b530642b0b7',
    'maps': 'c2502fc0fc0a38dd591fc817f1babac42af028746a9e3945e9a3aa15e92d5667',
    'Star': '68429146074f92cd8afb7917f0c1d2fe8bdd3956c10383c634cead9712942b07',
    'star': '56a28b77fe0c7ddadb56d8b161ed0bb2c7a800dae5560807d3741bfb5ec15481',
    'bad file': 'd419ba4fb1c029b2a3469ac73cd121206b8383f182304b78ab38d234d251b135',
    'bad volume': '2259953dd08a36bed519514a5e3d1fe454238a05144d6787dfa6fd03288e0d96',
}


def main(qemu, machine, kernel):
    with tempfile.TemporaryDirectory() as temp:
        disk = Path(temp) / 'library.img'
        tool = Path(__file__).resolve().parents[1] / 'tools/library_disk.py'
        subprocess.run([sys.executable, '-B', tool, disk], timeout=5, check=True)
        original = disk.read_bytes()

        def visit(route, snapshot=False):
            # Most boots use a writable disposable drive so an unintended guest
            # write cannot be hidden by the interactive target's overlay.
            before = disk.read_bytes()
            with display(qemu, machine, kernel, disk, snapshot=snapshot) as (send, expect, screen):
                for keys, name in route:
                    if keys:
                        send(keys)
                        expect(keys)
                    deadline = time.monotonic() + 5
                    while True:
                        actual = hashlib.sha256(screen()).hexdigest()
                        if actual == FRAMES[name]:
                            break
                        if time.monotonic() >= deadline:
                            raise RuntimeError(f'{machine}: wrong {name} frame after {keys!r}: {actual}')
                        time.sleep(0.02)
            if disk.read_bytes() != before:
                raise RuntimeError('explorer changed its source image')

        visit([(b'', 'root'), (b'e', 'menu'), (b'b', 'root'), (b'ee', 'guides'),
               (b'ee', 'page1'), (b'd', 'page2'), (b's', 'page3'), (b'a', 'page2'),
               (b'w', 'page1'), (b'b', 'guides'), (b'dee', 'notes'), (b'ee', 'moth'),
               (b'bbb', 'root'), (b'dee', 'welcome'), (b'bdee', 'sealed'), (b'bdee', 'binary'),
               (b'bdee', 'archive'), (b'b', 'parent'), (b'dee', 'empty'), (b'baaaaasee', 'maps'),
               (b'ee', 'Star'), (b'bdee', 'star'), (b'bbwrdee', 'welcome')])
        # The first extent belongs to Welcome.txt. Its checksum failure must
        # release the lease and leave the neighboring sealed file accessible.
        damaged = bytearray(original)
        damaged[2048] ^= 1
        disk.write_bytes(damaged)
        visit([(b'', 'root'), (b'dee', 'bad file'), (b'ree', 'bad file'), (b'dee', 'sealed')])
        damaged[:2048] = bytes(2048)
        disk.write_bytes(damaged)
        visit([(b'', 'bad volume'), (b'r', 'bad volume')])
        disk.write_bytes(original)
        visit([(b'', 'root'), (b'eeee', 'page1'), (b'bb', 'root')], snapshot=True)
        print(f'{machine}: rooms, metadata, text, binary, recovery and unchanged media passed')


if __name__ == '__main__':
    main(*sys.argv[1:])
