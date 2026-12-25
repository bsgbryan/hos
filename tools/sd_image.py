# SPDX-License-Identifier: MIT OR Apache-2.0
"""Build HOS Pi 3B+ lab disks. No disk device, mount or kernel inputs."""
import argparse
import hashlib
import json
import os
import struct
import subprocess
import tempfile
import urllib.request
from pathlib import Path

REV = '9e4cd2592a1012a79b70e1abe6ed71953c4a0c37'
BASE = f'https://raw.githubusercontent.com/raspberrypi/firmware/{REV}/boot/'
DTB = 'bcm2710-rpi-3-b-plus.dtb'
OVERLAY = 'overlays/disable-bt.dtbo'
PINS = {
    'bootcode.bin': '3d04e3f6b3c62981c38a31429cae62aab14cfd99dedd56403c36216ac08bb16d',
    'start.elf': '2576d0f816a9e38372ff13544797caf27b73df8f5572310c6e1c3213dafcd3dd',
    'fixup.dat': 'f81b89fe4cc360a653ecffd832d403fb9156848c77c608f547102803495ee173',
    DTB: '9c2f2eecba23739fb2ba6462de9950aeb851ed7bde53b87d447ac1cabcc0c406',
    OVERLAY: 'ea69d22dedc607fee75eec57d8a4cc0f0eab93cd75393e61a64c49fbac912d02',
    'LICENCE.broadcom': 'c7283ff51f863d93a275c66e3b4cb08021a5dd4d8c1e7acc47d872fbe52d3d6b',
    'COPYING.linux': 'af8067302947c01fd9eee72befa54c7e3ef8a48fecde7fd71277f2290b2bf0f7',
}
CONFIG = b'arm_64bit=1\nkernel=kernel8.img\nenable_uart=1\ninit_uart_clock=48000000\ndtoverlay=disable-bt\n'
MODES = {'sd_image': 'echo', 'sd_handoff': 'handoff', 'sd_uart_trial': 'uart_trial',
         'sd_frame_trial': 'frame_trial', 'sd_frame_stress': 'frame_stress'}


def destination(mode):
    if mode not in MODES.values():
        raise ValueError('unknown Pi 3B+ mode')
    root = Path('target/sd/rpi3')
    return directory(root if mode == 'echo' else root / mode)
LIMIT = 4 * 1024 * 1024
SECTOR, TOTAL, START, RESERVED, FAT = 512, 131072, 2048, 32, 1024
DATA = START + RESERVED + 2 * FAT


def digest(data):
    return hashlib.sha256(data).hexdigest()


def directory(path):
    for part in [*reversed(path.parents), path]:
        if part.is_symlink():
            raise ValueError(f'refusing linked directory: {part}')
        part.mkdir(exist_ok=True)
    return path


def checked(path):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f'expected regular file: {path}')
    with path.open('rb') as stream:
        data = stream.read(LIMIT + 1)
    if not 0 < len(data) <= LIMIT:
        raise ValueError(f'invalid size: {path}')
    return data


def firmware(prepare):
    cache = directory(Path('target/firmware') / REV)
    files = {}
    for name, expected in PINS.items():
        path = cache / name
        directory(path.parent)
        if path.is_symlink():
            raise ValueError(f'refusing linked input: {name}')
        fetch = not path.exists()
        if fetch:
            if not prepare:
                raise ValueError(f'missing {name}; run make prepare_firmware BSP=rpi3')
            with urllib.request.urlopen(BASE + name, timeout=20) as response:
                data = response.read(LIMIT + 1)
        else:
            data = checked(path)
        if digest(data) != expected:
            raise ValueError(f'wrong SHA-256: {path}; remove that cache file and prepare again')
        if fetch:
            with tempfile.TemporaryDirectory(dir=cache) as tmp:
                download = Path(tmp) / 'download'
                download.write_bytes(data)
                os.link(download, path)
        files[name] = data
    return files


def entry(alias, cluster, size=0, long_name=None):
    # Only the DTB and overlay need long names. Their aliases are fixed and unique.
    short = alias.encode('ascii')
    records = bytearray()
    if long_name:
        checksum = 0
        for byte in short:
            checksum = (((checksum >> 1) | (checksum << 7)) + byte) & 255
        units = [*map(ord, long_name), 0]
        units += [65535] * (-len(units) % 13)
        for i in reversed(range(0, len(units), 13)):
            seq = (i // 13 + 1) | (64 if i + 13 == len(units) else 0)
            chars = struct.pack('<13H', *units[i:i+13])
            records += struct.pack('<B10sBBB12sH4s', seq, chars[:10], 15, 0, checksum,
                                   chars[10:22], 0, chars[22:])
    # Fixed FAT date 1980-01-01; the two directory entries for . and .. also use this.
    return records + struct.pack(
        '<11sB2x7HI', short, 32 if size else 16, 0, 33, 33, cluster >> 16, 0, 33, cluster & 65535, size)


def disk(files, kernel):
    if not 0 < len(kernel) <= LIMIT:
        raise ValueError('echo kernel must be 1 byte to 4 MiB')
    image = bytearray(TOTAL * SECTOR)
    struct.pack_into('<B3sB3sII', image, 446, 0, b'\x20\x21\0', 12, b'\x28\x20\x08', START, TOTAL - START)
    image[510:512] = b'\x55\xaa'
    boot = bytearray(SECTOR)
    struct.pack_into('<3s8sHBHBHHBHHHIIIHHIHH', boot, 0, b'\xebX\x90', b'HOS     ', SECTOR, 1,
                     RESERVED, 2, 0, 0, 248, 0, 63, 255, START, TOTAL - START, FAT, 0, 0, 2, 1, 6)
    struct.pack_into('<BxBI11s8s', boot, 64, 128, 41, 0x484f5333, b'NO NAME    ', b'FAT32   ')
    boot[510:] = b'\x55\xaa'
    fat = bytearray(FAT * SECTOR)
    struct.pack_into('<4I', fat, 0, 0x0ffffff8, 0xffffffff, 0x0fffffff, 0x0fffffff)
    # One sector per cluster. Reserve clusters 2 and 3 for root and overlays.
    cursor = 4

    def install(alias, data, name=None):
        nonlocal cursor
        first = cursor
        cursor += (len(data) + SECTOR - 1) // SECTOR
        if cursor - 2 > TOTAL - DATA or cursor * 4 > len(fat):
            raise ValueError('image capacity exceeded')
        for c in range(first, cursor):
            struct.pack_into('<I', fat, c * 4, c + 1 if c + 1 < cursor else 0x0fffffff)
        offset = (DATA + first - 2) * SECTOR
        image[offset:offset + len(data)] = data
        return entry(alias, first, len(data), name)

    root = install('BOOTCODEBIN', files['bootcode.bin'])
    root += install('START   ELF', files['start.elf'])
    root += install('FIXUP   DAT', files['fixup.dat'])
    root += install('BCM271~1DTB', files[DTB], DTB)
    root += install('CONFIG  TXT', CONFIG)
    root += install('KERNEL8 IMG', kernel)
    root += entry('OVERLAYS   ', 3)
    overlays = entry('.          ', 3) + entry('..         ', 0)
    overlays += install('DISABL~1DTB', files[OVERLAY], 'disable-bt.dtbo')
    info = bytearray(SECTOR)
    struct.pack_into('<I', info, 0, 0x41615252)
    struct.pack_into('<III', info, 484, 0x61417272, TOTAL - DATA - cursor + 2, cursor)
    info[510:] = b'\x55\xaa'
    for sector, payload in [(START, boot), (START + 1, info), (START + 6, boot), (START + 7, info),
                            (START + RESERVED, fat), (START + RESERVED + FAT, fat),
                            (DATA, root), (DATA + 1, overlays)]:
        image[sector * SECTOR:sector * SECTOR + len(payload)] = payload
    return image


def build_kernel(tmp, mode='echo'):
    if mode not in MODES.values():
        raise ValueError('unknown Pi 3B+ mode')
    features = 'bsp_rpi3' if mode == 'echo' else 'bsp_rpi3,' + mode
    # Separate Cargo artifacts prevent a stale Pi 4 or graphical kernel being picked up.
    target = 'aarch64-unknown-none-softfloat'
    flags = '-C target-cpu=cortex-a53 -D warnings -D missing_docs'
    if mode == 'frame_stress':
        flags += ' -C opt-level=s'
    subprocess.run(['cargo', 'build', '--offline', '--locked', '--release', '-p', 'hos', '--bin', 'kernel',
                    '--target', target, '--target-dir', tmp, '--no-default-features', '--features', features],
                   check=True, env={**os.environ, 'RUSTFLAGS': flags}, timeout=180)
    kernel = tmp / 'kernel8.img'
    subprocess.run(['rust-objcopy', '--strip-all', '-O', 'binary', tmp / target / 'release/kernel', kernel],
                   check=True, timeout=30)
    return checked(kernel)


def publish(out, files, kernel, mode='echo'):
    if mode not in MODES.values():
        raise ValueError('unknown Pi 3B+ mode')
    for variant, marker in [('handoff', b'Handoff result:'), ('uart_trial', b'HOS trial: U1 ready'),
                            ('frame_trial', b'Frame trial:'), ('frame_stress', b'Frame stress:')]:
        expected = variant == mode or (variant == 'frame_trial' and mode == 'frame_stress')
        if (marker in kernel) != expected:
            raise ValueError('kernel does not match selected image mode')
    filename = 'hos-rpi3.img' if mode == 'echo' else f'hos-rpi3-{mode}.img'
    image = disk(files, kernel)
    sha = digest(image)
    result = out / sha
    notices = {name: files[name] for name in ('LICENCE.broadcom', 'COPYING.linux')}
    for name in ('LICENSE-MIT', 'LICENSE-APACHE', 'THIRD_PARTY.md', 'LICENSES/Rust-compiler-builtins.txt'):
        notices[Path(name).name] = checked(Path(name))
    manifest = dict(board='Pi 3B+', firmware=BASE, inputs=PINS, kernel=digest(kernel),
                    config=CONFIG.decode(), image=sha, notices={k: digest(v) for k, v in notices.items()},
                    scope='Local development only; mixed terms. See PROVENANCE.md before sharing.')
    # Keep the original echo manifest byte-compatible with existing bundles.
    if mode != 'echo':
        manifest['mode'] = mode
    outputs = {filename: image, filename + '.sha256': f'{sha}  {filename}\n'.encode(),
               'manifest.json': (json.dumps(manifest, sort_keys=True, indent=2) + '\n').encode()}
    outputs.update({'notices/' + k: v for k, v in notices.items()})
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        stage = Path(tmp) / 'bundle'
        if result.is_symlink() or (result.exists() and not result.is_dir()):
            raise ValueError('unsafe bundle destination')
        existing = result.exists()
        folder = result if existing else stage
        if not existing:
            (folder / 'notices').mkdir(parents=True)
        if (folder / 'notices').is_symlink():
            raise ValueError('unsafe notices directory')
        for name, content in outputs.items():
            path = folder / name
            if not existing:
                path.write_bytes(content)
            if path.is_symlink() or not path.is_file() or path.stat().st_size != len(content):
                raise ValueError(f'invalid output: {name}')
            with path.open('rb') as stream:
                if hashlib.file_digest(stream, 'sha256').hexdigest() != digest(content):
                    raise ValueError(f'output mismatch: {name}')
        if not existing:
            stage.rename(result)
    return result / filename


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=['prepare_firmware', *MODES])
    action = parser.parse_args().action
    prepare = action == 'prepare_firmware'
    try:
        inputs = firmware(prepare)
        if prepare:
            print('Verified firmware:', REV)
        else:
            selected = MODES[action]
            output = destination(selected)
            with tempfile.TemporaryDirectory(dir=output) as work:
                print(publish(output, inputs, build_kernel(Path(work), selected), selected))
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        parser.exit(1, f'HOS SD: {error}\n')
