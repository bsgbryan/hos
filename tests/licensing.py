# SPDX-License-Identifier: MIT OR Apache-2.0
"""HOS checkout diagnostics. Inventory changes require separate human review."""

import hashlib
import re
import subprocess
import time
import tomllib
import unittest
from pathlib import Path
from typing import NamedTuple

ROOT = Path(__file__).resolve().parents[1]
INDEX = 'LICENSES/inventory.tsv'
DUAL = 'MIT OR Apache-2.0'
MARKER = 'SPDX-License-' + 'Identifier:'
GROUPS = {'base', 'integration', 'block', 'hosfs', 'ecs', 'simulation', 'graphics',
          'kenney', 'adventure', 'explorer', 'review'}
ART = 'assets/kenney_micro-roguelike/'
PINNED = {
    'license': {'LICENSE-MIT', 'LICENSE-APACHE', 'LICENSES/Rust-compiler-builtins.txt',
                'LICENSES/PolyForm-Noncommercial-1.0.0.txt'},
    'credits': {'THIRD_PARTY.md'},
    'CC0-1.0': {ART + 'License.txt', ART + 'Tilesheet.txt',
                ART + 'Tilemap/colored_tilemap_packed.png', 'src/kenney.bin'},
}
METADATA = {'.gitignore', '.zed/settings.json', 'Cargo.lock', 'Cargo.toml'}
NOTICE = re.compile(r'copyright|richter|tutorial|ruspiro|\bkenney\b|micro roguelike|\bCC0\b', re.IGNORECASE)
REQUIRED = set().union(*PINNED.values(), METADATA, {INDEX, 'LICENSING.md', 'Makefile', 'PROVENANCE.md'})


class Entry(NamedTuple):
    group: str
    kind: str
    digest: str


def kind_for(path):
    for kind, paths in PINNED.items():
        if path in paths:
            return kind
    if path in METADATA:
        return 'metadata'
    if path == INDEX or path.endswith('.md'):
        return 'document'
    if path == 'Makefile' or path.endswith(('.rs', '.py', '.s', '.ld', '.dts')):
        return DUAL
    return None


def inventory(text):
    lines = text.splitlines()
    if not lines or lines[0] != 'path\tgroup\tkind\tsha256':
        raise ValueError('invalid inventory header')
    rows = {}
    for number, line in enumerate(lines[1:], 2):
        fields = line.split('\t')
        if len(fields) != 4:
            raise ValueError(f'line {number}: expected four fields')
        path, group, kind, digest = fields
        if path in rows:
            raise ValueError(f'{path}: duplicate inventory entry')
        if group not in GROUPS or (group == 'kenney') != (kind == 'CC0-1.0'):
            raise ValueError(f'{path}: invalid review group')
        if kind != kind_for(path):
            raise ValueError(f'{path}: invalid licensing boundary')
        if (not re.fullmatch(r'[a-f0-9]{64}|-', digest) or (kind in PINNED and digest == '-')
                or (kind in {'document', 'metadata'} and digest != '-')):
            raise ValueError(f'{path}: invalid fingerprint')
        rows[path] = Entry(group, kind, digest)
    return rows


def fingerprint(data):
    return hashlib.sha256(data).hexdigest() if data else '-'


def notices(text):
    # Also preserve embedded notices, e.g. the former null console in src/console.rs.
    return ''.join(line + '\n' for line in text.splitlines()
                   if line.startswith(('//', ' * ', '# ', '"""', 'Artwork:')) and NOTICE.search(line)).encode()


def check_file(path, entry, data):
    if entry.kind in PINNED:
        if fingerprint(data) != entry.digest:
            return 'reviewed text or asset changed'
        return None
    text = data.decode('utf-8')
    if entry.kind == DUAL:
        prefix = '#' if path == 'Makefile' or path.endswith('.py') else '/*' if path.endswith('.ld') else '//'
        if text.count(MARKER) != 1 or text.lstrip('\n').partition('\n')[0] != f'{prefix} {MARKER} {DUAL}':
            return f'expected one leading {MARKER} {DUAL}'
        if fingerprint(notices(text)) != entry.digest:
            return 'attribution or modification notice changed'
        if path == 'Makefile' and f'\tcp {ART}License.txt $(display_out)/Kenney-CC0.txt' not in text.splitlines():
            return 'graphical image notice copy missing'
    elif path == 'Cargo.toml':
        manifest = tomllib.loads(text)
        package = manifest.get('package')
        if (not isinstance(package, dict) or package.get('name') != 'hos' or package.get('license') != DUAL
                or 'license-file' in package or 'workspace' in manifest):
            return 'review package licensing and workspace boundaries'
    elif path == 'Cargo.lock':
        packages = tomllib.loads(text).get('package')
        if (not isinstance(packages, list) or len(packages) != 1 or not isinstance(packages[0], dict)
                or packages[0].get('name') != 'hos' or set(packages[0]) != {'name', 'version'}):
            return 'review dependency provenance and distribution notices'
    elif path == 'LICENSING.md' and '**None at this revision.**' not in text:
        return 'review component designations and package terms'
    return None


def checkout():
    result = subprocess.run(['git', 'ls-files', '-z', '--cached', '--others', '--exclude-standard'],
                            cwd=ROOT, capture_output=True, check=True, timeout=10)
    return {item.decode() for item in result.stdout.split(b'\0') if item}


def read_file(path):
    file = ROOT / path
    if file.is_symlink() or not file.is_file() or file.resolve() != file:
        raise ValueError('missing or not a regular checkout file')
    return file.read_bytes()


def audit(paths, read):
    try:
        rows = inventory(read(INDEX).decode())
    except (ValueError, OSError) as error:
        return [f'{INDEX}: {error}']
    errors = []
    for path in sorted(paths | rows.keys() | REQUIRED):
        if path not in paths:
            issue = 'reviewed path missing'
        elif path not in rows:
            issue = 'unreviewed path'
        else:
            try:
                issue = check_file(path, rows[path], read(path))
            except (OSError, ValueError) as error:
                issue = str(error)
        if issue:
            errors.append(f'{path}: {issue}')
    return errors


class Licensing(unittest.TestCase):
    def setUp(self):
        self.paths = REQUIRED | {'src/library.rs', 'src/console.rs'}
        self.files = dict.fromkeys(self.paths, b'fixture')
        self.files['LICENSING.md'] = b'**None at this revision.**'
        self.files['Cargo.toml'] = f'[package]\nname = "hos"\nlicense = "{DUAL}"\n'.encode()
        self.files['Cargo.lock'] = b'[[package]]\nname = "hos"\nversion = "1.0.0"\n'
        self.files['Makefile'] = (f'# {MARKER} {DUAL}\n'
                                  f'\tcp {ART}License.txt $(display_out)/Kenney-CC0.txt\n').encode()
        self.files['src/library.rs'] = f'// {MARKER} {DUAL}\n'.encode()
        self.files['src/console.rs'] = self.files['src/library.rs'] + b'fn f() {}\n// Copyright Example\n'
        lines = ['path\tgroup\tkind\tsha256']
        for path, data in self.files.items():
            kind = kind_for(path)
            group = 'kenney' if kind == 'CC0-1.0' else 'base'
            digest = fingerprint(data if kind in PINNED else notices(data.decode()))
            lines.append(f'{path}\t{group}\t{kind}\t{digest}')
        self.files[INDEX] = '\n'.join(lines).encode()

    def scan(self, paths):
        return audit(paths, self.files.__getitem__)

    def test_new_moved_and_removed(self):
        paths = self.paths - {'src/library.rs'} | {'src/new name.rs', 'moved.rs'}
        self.assertEqual(self.scan(paths), ['moved.rs: unreviewed path',
                         'src/library.rs: reviewed path missing', 'src/new name.rs: unreviewed path'])

    def test_inventory_diagnostics(self):
        header = 'path\tgroup\tkind\tsha256\n'
        row = f'file.rs\tbase\t{DUAL}\t-\n'
        for text, error in [('', 'header'), (header + 'x', 'four fields'), (header + row * 2, 'duplicate'),
                            (header + row.replace('base', 'unknown'), 'group'),
                            (header + row.replace(DUAL, 'document'), 'boundary'),
                            (header + row.replace(DUAL, 'PolyForm-Noncommercial-1.0.0'), 'boundary'),
                            (header + 'LICENSE-MIT\tbase\tlicense\t-', 'fingerprint')]:
            with self.subTest(text=text), self.assertRaisesRegex(ValueError, error):
                inventory(text)

    def test_headers(self):
        entry = Entry('base', DUAL, '-')
        line = f'// {MARKER} {DUAL}\n'
        self.assertIsNone(check_file('a.rs', entry, line.encode()))
        for bad in ['', line * 2, 'fn f() {}\n' + line, line.replace(DUAL, 'MIT'),
                    line.replace(DUAL, 'PolyForm-Noncommercial-1.0.0'), line.replace('//', '#')]:
            with self.subTest(bad=bad):
                self.assertEqual(check_file('a.rs', entry, bad.encode()), f'expected one leading {MARKER} {DUAL}')

    def test_package(self):
        entry = Entry('integration', 'metadata', '-')
        good = self.files['Cargo.toml'].decode()
        self.assertIsNone(check_file('Cargo.toml', entry, good.encode()))
        for bad in ['[package]', good.replace(DUAL, 'MIT'), good + '[workspace]',
                    good + 'license-file = "other"', '[other]\n' + good.splitlines()[-1]]:
            self.assertEqual(check_file('Cargo.toml', entry, bad.encode()),
                             'review package licensing and workspace boundaries')

    def test_dependency_and_policy_drift(self):
        self.files['Cargo.lock'] += b'[[package]]\nname = "other"\n'
        self.files['LICENSING.md'] = b'new terms'
        self.assertEqual(self.scan(self.paths), [
            'Cargo.lock: review dependency provenance and distribution notices',
            'LICENSING.md: review component designations and package terms'])

    def test_missing_or_unreadable_evidence(self):
        self.files['Cargo.toml'] = b'[package'
        errors = self.scan(self.paths)
        self.assertEqual(len(errors), 1)
        self.assertTrue(errors[0].startswith('Cargo.toml: '))
        self.files[INDEX] = b''
        self.assertEqual(self.scan(self.paths), [f'{INDEX}: invalid inventory header'])
        self.assertEqual(audit(set(), lambda path: b'path\tgroup\tkind\tsha256\n'),
                         [f'{path}: reviewed path missing' for path in sorted(REQUIRED)])

    def test_notice_and_asset_drift(self):
        rows = inventory(self.files[INDEX].decode())
        for path in set().union(*PINNED.values()):
            with self.subTest(path=path):
                self.assertEqual(check_file(path, rows[path], self.files[path] + b'!'),
                                 'reviewed text or asset changed')
        path = 'src/console.rs'
        original = self.files[path]
        self.assertIsNone(check_file(path, rows[path], original + b'\n// ordinary change'))
        edited = original.replace(b'Copyright Example', b'')
        self.assertEqual(check_file(path, rows[path], edited), 'attribution or modification notice changed')
        path = 'Makefile'
        edited = self.files[path].replace(b'\tcp assets/', b'\techo assets/')
        self.assertEqual(check_file(path, rows[path], edited), 'graphical image notice copy missing')

    def test_stress_and_recovery(self):
        extra = {f'new/{n}.rs' for n in range(10000)}
        errors = self.scan(self.paths | extra)
        self.assertEqual(errors, [f'{path}: unreviewed path' for path in sorted(extra)])
        self.assertEqual(self.scan(self.paths), [])

    def test_performance_checkout(self):
        start = time.monotonic()
        paths = checkout()
        errors = audit(paths, read_file)
        self.assertFalse(errors, '\n'.join(errors))
        elapsed = time.monotonic() - start
        print(f'Licensing: {len(paths)} paths checked in {elapsed:.3f}s')
        self.assertLess(elapsed, 5.0, 'local checkout licensing budget exceeded')


if __name__ == '__main__':
    unittest.main()
