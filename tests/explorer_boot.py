# SPDX-License-Identifier: MIT OR Apache-2.0
"""Drive HOSFS through UART and compare real QEMU scanout, never host-rendered substitutes."""

import hashlib
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from adventure_boot import GOLD, PAUSED, PLAY, visible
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


WORKSHOP = {
    'corrupt copy': '76504513ba6abde23eb662b2e9442f70b1faeb1d5b768dfd6fdc45ec50f71f40',
    'carrying': 'f4f554e85f5edfb1593bea41cc639302df7bca136fec39ad72bde19a5483c435',
    'root': '9fde4eec57192eb567fb777d1f659615c25fb98a9a2e5f0954f1c98af9e476a0',
    'desk': 'fd9d7d7f4c0217c944267c45cf90f23383d630e1e4ae337a7f22e432577de9d9',
    'file': '71970533ba00e3b8d1c657127a861386194419b2333dd9fc5e7f2ca3dbd15add',
    'draft': 'bea9fe0fff2bda0a13c5b355fd756e8ab5cf9a15b654bdb646957dfc83881317',
    'saved': '481cd81633debdfda69012bcb14c65e03724cb2eeb8e04ed167414a3f75699c1',
    'rename': '23b1d220d20297dc1b4b2d44d908c7bd2b92371f3f07331838dae8d1b1e4e09d',
    'copy': '017bc6c39023063b4f78c5e255b789ff85ac47317bfd5623149b1ef6deee67da',
    'move': '1e16b64f69010b9e036c82a73279f8cfa04fac1b39d776f880ad8b9a3bca6aa4',
    'delete': '20fc69a21beaae17568806089858ce2a9e9b39d594f5d7235828fceefbd5d60e',
    'log': '27201eb8ea7587682b8b8c19a808fd368a088dd7056675624e2d6b81ce5b7e6b',
}


DESKTOP = {
    'home': '085e1493c9d98beb05902da62cbd9806e0726eeed7706963f723b300bf5982dd',
    'workshop door': '07a387efa46e68a870e7f09b1f8ef3881fa77a3cef816b537da5df9c14979ae1',
    'arcade door': '64cb4487fa692c7900b14e95e70f5b4d17dd0d7fee95ec461dcb2906055b84b9',
    'observatory door': '6929f40389a867b459ee7ee5988b1a86f9796ce2ed0b4d37797354e225ae8b11',
    'settings door': 'ec6d56c0e7b44bd193b0513217c9a1a2d5fb65fa3a52a3a698ba0199d8cb6673',
    'defaults': 'b252d315d240cfedbe112e30a1bd0792e1c06d03004dcff99d51971868235b86',
    'enabled': 'f6109b2313426aa49897186e4a76a1f4f53515675553283dfe6864e3f6be6224',
    'disabled': '64cc94dcf4ab9842415b8e96a6efd1de9a99d3db1bfa013d94ca6d4d10ced7e0',
    'ram': 'ce79887b9bb95d7d3023ffb5c65fb6cca9238e0a395bb96c69bb71b5a0d2a75e',
    'ram enabled': 'd91b378a48c4161e648cc38856d9527d49fbc1bd746afe821d8a7edfbb77add2',
    'bright settings': '7eca5ece13c7581c35712beaf618d47d993b58afb76d1fb59146b40ed632480c',
    'bright library': '3ecbbef32a20492996ea4a0565b9e5c25a27dd4f279f9762b11ef6a95af14c56',
    'bright workshop': 'b0fe88be27a733472a549074d72204d348dd83331a359d1fa5bb9229242dd30c',
    'quick library': '6e8f9ad485e54a35de23ae5856a246b641ddfa77465ee37c283cc4d90c4b8582',
    'quick guides': '78b7c579c2110136d0c6652eb588da6aadefcfd3fd714fcd72af2358f7384911',
    'quick workshop': '62c29572fa21a1852ff1fb47decdf346e2ccf2707af11c092842acc968477c8e',
    'workshop welcome': '297157cca28ee7bc607bc08c8e4904f31299ab3e9c917f7b7e1392c0190ca5a5',
    'page1': FRAMES['page1'], 'page2': FRAMES['page2'],
    'library': FRAMES['root'], 'workshop': WORKSHOP['root'], 'bad volume': FRAMES['bad volume'],
    'no media': '7a00d8789f67f5b5d645e811b277ec4bd8c36704d3b6c2a4d826fafb5dc37ec2',
    'draft q': 'c17166ca47ce3a03e4b59de1c062e58029a34e9c558af088293be8bc0caae8b7',
    'read q': 'caa3cfb5464f29f45cfd2b36bc6bc168f172becb83dd38271b3fb16bd45a9a3d',
    'arcade': '2ef11afcc860e79d1b1e7b4cd85e274884cd96ea9a8ce176d39fa77d62f43299',
    'suspended': 'a3ae4132cd42ab0ef0299c2f74cb366254475955a1513e4295226f03c9567bc0',
    'loaded': 'b8a34a7f046f39d2b5e84bc14a81433eb26fa821f7f05aa0bef1d11b257c90db',
    'reserved': 'fe8c4247ab591c113d93288435241f92ec75e8a97ed11610cbc63483102b8988',
}


def check_sessions(disk, original, visit):
    disk.write_bytes(original)
    visit([(b'c', 'settings door'), (b'e', 'defaults'), (b'pti', 'enabled'),
           (b'q', 'bright settings'), (b'a', 'bright library'), (b'e', 'quick library'),
           (b'e', 'quick guides'), (b'e', 'page1'), (b'd', 'page2'), (b'q', 'bright library')], writes=True)
    # Check actual sector boundaries and names, not just the guest's decoder.
    start, end = 129 * 512, 131 * 512
    saved = disk.read_bytes()
    banks = [saved[start:start + 512], saved[start + 512:end]]
    generations = [int.from_bytes(b[8:16], 'little') for b in banks]
    newest = max(generations) % 2
    bank = banks[newest]
    if (abs(generations[0] - generations[1]) != 1 or bank[:8] != b'HOSV1\0\x07\0'
            or bank[16:112].rstrip(b'\0') != b'/Guides' or bank[112:208].rstrip(b'\0') != b'/Guides/Book.txt'
            or bank[208:210] != b'\x02\0' or saved[:start] != original[:start] or saved[end:] != original[end:]):
        raise RuntimeError('incorrect bookmark, generation or write outside session banks')
    visit([(b'', 'bright library'), (b'e', 'page2'), (b'q', 'bright library')])
    damaged = bytearray(saved)
    damaged[start + newest * 512 + 208] ^= 1
    disk.write_bytes(damaged)
    visit([(b'', 'bright library'), (b'e', 'quick library')])
    damaged[start + (1 - newest) * 512 + 508] ^= 1
    disk.write_bytes(damaged)
    visit([(b'', 'home'), (b'ce', 'defaults')])
    disk.write_bytes(saved)
    visit([(b'e', 'page2'), (b'qde', 'quick workshop'), (b'de', 'workshop welcome'),
           (b'q', 'bright workshop')], writes=True)
    visit([(b'', 'bright workshop'), (b'e', 'workshop welcome'), (b'qae', 'page2'),
           (b'qce', 'enabled'), (b'xqa', 'bright library'), (b'e', 'quick library'),
           (b'qde', 'quick workshop'), (b'qce', 'enabled'), (b'p', 'disabled')], writes=True)
    visit([(b'', 'home'), (b'ce', 'defaults')])
    after = disk.read_bytes()
    if after[:start] != original[:start] or after[end:] != original[end:]:
        raise RuntimeError('preferences changed the filesystem or surrounding media')
    # Never overwrite a future format, even after an explicit opt-in.
    disk.write_bytes(original[:start] + b'HOSV2' + original[start + 5:])
    visit([(b'ce', 'ram'), (b'pti', 'ram enabled'), (b'q', 'bright settings')])
    visit([(b'ce', 'ram'), (b'pti', 'ram enabled')], missing=True)


def check_desktop(disk, original, visit):
    visit([(b'', 'home'), (b'enxfmt', 'library'), (b'qd', 'workshop door'), (b'e', 'workshop'),
           (b'qaeqdeq' * 4, 'workshop door'), (b's', 'observatory door'), (b'e', 'stats'),
           (b'r', 'refresh'), (b'qa', 'arcade door'), (b'e', 'arcade')])
    # Queue returns behind an edit and a checkpoint. Each subsequent client
    # must see a committed volume, with no input consumed by its predecessor.
    visit([(b'defquiet\neeiq', 'draft q'), (b'\x13qaesdee', 'read q'), (b'qse', 'arcade'),
           (b'gde', 'playing'), (b'q', 'arcade door'), (b'e', 'suspended'),
           (b'kq', 'arcade door'), (b'wdesddm', 'reserved')], writes=True)
    saved = disk.read_bytes()
    if (saved[65536:] != original[65536:] or b'ADV\x01' not in saved[:65536]
            or b'q'.ljust(512, b'\0') not in saved[2048:65536]):
        raise RuntimeError('wrong desktop extents or write outside HOSFS')
    visit([(b'esdee', 'read q'), (b'qsel', 'loaded'), (b'qwdesddxtm', 'reserved'),
           (b'qefquest\nq', 'workshop door')])
    visit([(b'e', 'no media'), (b'qsekq', 'arcade door')], missing=True)
    disk.write_bytes(bytes(65536) + original[65536:])
    visit([(b'e', 'bad volume'), (b'qsekq', 'arcade door'), (b'we', 'bad volume')])
    disk.write_bytes(original[:65536] + bytes(len(original) - 65536))
    visit([(b'sekq', 'arcade door'), (b'we', 'library'), (b'qce', 'ram'), (b'pti', 'ram enabled')])
    check_sessions(disk, original, visit)


def check_workshop(disk, original, visit):
    visit([(b'', 'root'), (b'nDesk\r', 'desk'), (b'eefDraft\n', 'file'), (b'eeiHello', 'draft'),
           (b'\x13', 'saved'), (b'tLog\n', 'rename'), (b'cbvCopy\n', 'copy'),
           (b'maeevMoved\n', 'move'), (b'x', 'delete'), (b'n', 'move')], writes=True)
    raw = disk.read_bytes()
    # Generation 7 is in the odd bank. Check both copies independently of
    # how the guest displays them; the move must not alias the original.
    bank = raw[1024:2048]
    if int.from_bytes(bank[16:24], 'little') != 7 or raw[65536:] != original[65536:]:
        raise RuntimeError('wrong commit count or out-of-volume write')
    extents = set()
    for slot, name in [(14, b'Log'), (15, b'Moved')]:
        start = 64 + 32 * (slot - 1)
        record = bank[start:start + 32]
        offset = record[2] * 512
        if (record[:2] != b'\x02\x0d' or record[12:].rstrip(b'\0') != name or record[4:6] != b'\x05\0'
                or raw[offset:offset + 512] != b'Hello'.ljust(512, b'\0') or offset in extents):
            raise RuntimeError(f'bad copy or moved extent: {name!r}')
        extents.add(offset)
    visit([(b'sdeed', 'move'), (b'x', 'delete'), (b'Y', 'rename'), (b'ee', 'log')], writes=True)
    if int.from_bytes(disk.read_bytes()[16:24], 'little') != 8:
        raise RuntimeError('delete not committed exactly once')
    visit([(b'sdeeee', 'log'), (b'i!\x1bYee', 'log')])
    # Damage a source extent. A failed copy must not leave an empty entry.
    corrupt = bytearray(original)
    corrupt[2048] ^= 1
    disk.write_bytes(corrupt)
    visit([(b'', 'root'), (b'dcvBad\n', 'corrupt copy'), (b'ar', 'carrying'), (b'\x1b', 'root')])
    # Duplicate destination, sealed editor, binary editor and invalid names.
    disk.write_bytes(original)
    visit([(b'', 'root'), (b'fWelcome.txt\nr', 'root'), (b'ddeeibaar', 'root'),
           (b'dddeeibaaar', 'root'), (b'fBad/Name\n\x1br', 'root')])
    disk.write_bytes(bytes(2048) + original[2048:])
    visit([(b'', 'bad volume'), (b'fX\nnFoo\nxYr', 'bad volume')])


def main(qemu, machine, kernel, mode='readonly'):
    with tempfile.TemporaryDirectory() as temp:
        disk = Path(temp) / 'library.img'
        tool = Path(__file__).resolve().parents[1] / 'tools/library_disk.py'
        options = ['--desktop'] if mode == 'desktop' else []
        subprocess.run([sys.executable, '-B', tool, *options, disk], timeout=5, check=True)
        original = disk.read_bytes()

        frames = {**WORKSHOP, 'bad volume': FRAMES['bad volume']} if mode == 'writable' else FRAMES

        if mode == 'desktop':
            frames = DESKTOP

        def visit(route, snapshot=False, *, writes=False, missing=False):
            # Most boots use a writable disposable drive so an unintended guest
            # write cannot be hidden by the interactive target's overlay.
            before = disk.read_bytes()
            with display(qemu, machine, kernel, None if missing else disk, snapshot=snapshot) as (send, expect, screen):
                stats = None
                for keys, name in route:
                    if keys:
                        send(keys)
                        expect(keys.replace(b'\r', b'\n'))
                    if name == 'playing':
                        visible(screen, (102, 594, GOLD), PLAY)
                        continue
                    if name == 'loaded':
                        visible(screen, (102, 594, GOLD), PAUSED)
                    if name in ('stats', 'refresh'):
                        # Label/footer pixels are deterministic; UART counters
                        # must change after echoing the entrance command.
                        deadline = time.monotonic() + 5
                        while True:
                            frame = visible(screen, (240, 18, 'ffda71'), (42, 480, 'ffeacf'), (168, 582, 'ffeacf'))
                            serial = frame[139*9*768:168*9*768]
                            if serial != stats:
                                stats = serial
                                break
                            if time.monotonic() >= deadline:
                                raise RuntimeError('stale UART counters')
                            time.sleep(0.02)
                        continue
                    deadline = time.monotonic() + 5
                    while True:
                        actual = hashlib.sha256(screen()).hexdigest()
                        if actual == frames[name]:
                            break
                        if time.monotonic() >= deadline:
                            raise RuntimeError(f'{machine}: wrong {name} frame after {keys!r}: {actual}')
                        time.sleep(0.02)
            if not writes and disk.read_bytes() != before:
                raise RuntimeError('explorer changed its source image')

        if mode == 'desktop':
            check_desktop(disk, original, visit)
            print(f'{machine}: village routing, counters, handoffs, saves, sessions and recovery passed')
            return

        if mode == 'writable':
            check_workshop(disk, original, visit)
            print(f'{machine}: workshop edits, transfers, cancellation, cold boots and corrupt media passed')
            return

        visit([(b'', 'root'), (b'nxtYcfmv', 'root'), (b'e', 'menu'), (b'b', 'root'), (b'ee', 'guides'),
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
