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
POLICY = f'**Cleared HOS software: {DUAL}. No separate commercial license.**'
REV = '58e3a396032e735eb9a30bcf1e20c832aaa27181'
LEGION = {'package': 'bsgbryan-legion', 'version': '=0.1.0', 'git': 'https://github.com/bsgbryan/legion', 'rev': REV}
LOCKED = {'name': LEGION['package'], 'version': '0.1.0', 'source': f"git+{LEGION['git']}?rev={REV}#{REV}"}
MARKER = 'SPDX-License-' + 'Identifier:'
GROUPS = {'base', 'integration', 'block', 'hosfs', 'ecs', 'simulation', 'graphics',
          'kenney', 'adventure', 'explorer', 'review'}
ART = 'assets/kenney_micro-roguelike/'
PINNED = {
    'license': {'LICENSE-MIT', 'LICENSE-APACHE', 'LICENSES/Rust-compiler-builtins.txt'},
    'credits': {'THIRD_PARTY.md'},
    'CC0-1.0': {ART + 'License.txt', ART + 'Tilesheet.txt',
                ART + 'Tilemap/colored_tilemap_packed.png', 'src/kenney.bin'},
}
MANIFESTS = {'Cargo.toml': 'hos', 'tests/Cargo.toml': 'hos-host-tests',
             'apps/adventure/Cargo.toml': 'hos-adventure', 'apps/explorer/Cargo.toml': 'hos-explorer'}
METADATA = {'.gitignore', '.zed/settings.json', 'Cargo.lock', *MANIFESTS}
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
    elif path in MANIFESTS:
        manifest = tomllib.loads(text)
        package = manifest.get('package')
        if (not isinstance(package, dict) or package.get('name') != MANIFESTS[path]
                or package.get('license') != DUAL or 'license-file' in package
                or package.get('publish') is not False or 'workspace' in package
                or package.get('version') != {'workspace': True} or package.get('autotests') is not False):
            return 'review package licensing and workspace boundaries'
        if manifest.get('dependencies') != {'legion': {'workspace': True}}:
            return 'review direct dependencies'
        workspace = manifest.get('workspace')
        if path == 'Cargo.toml':
            if (not isinstance(workspace, dict) or workspace.get('members') != ['tests', 'apps/adventure', 'apps/explorer']
                    or workspace.get('default-members') != ['.'] or workspace.get('resolver') != '3'
                    or workspace.get('dependencies') != {'legion': LEGION}
                    or set(workspace) != {'dependencies', 'members', 'default-members', 'resolver', 'package', 'lints'}
                    or not isinstance(workspace['package'], dict)
                    or set(workspace['package']) != {'version', 'edition'}):
                return 'review workspace membership and defaults'
        elif workspace is not None:
            return 'unexpected nested workspace'
    elif path == 'Cargo.lock':
        packages = tomllib.loads(text).get('package')
        if (not isinstance(packages, list) or len(packages) != len(MANIFESTS) + 1
                or packages.count(LOCKED) != 1
                or any(not isinstance(pkg, dict) or set(pkg) != {'name', 'version', 'dependencies'}
                       or not isinstance(pkg['name'], str) or not isinstance(pkg['version'], str)
                       or pkg['dependencies'] != [LEGION['package']] for pkg in packages if pkg != LOCKED)
                or {pkg['name'] for pkg in packages if pkg != LOCKED} != set(MANIFESTS.values())
                or len({pkg['version'] for pkg in packages if pkg != LOCKED}) != 1):
            return 'review dependency provenance and distribution notices'
    elif path == 'LICENSING.md' and POLICY not in text.splitlines():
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
        self.files['LICENSING.md'] = POLICY.encode()
        for path, name in MANIFESTS.items():
            self.files[path] = (f'[package]\nname = "{name}"\nlicense = "{DUAL}"\n'
                                'version.workspace = true\npublish = false\nautotests = false\n[dependencies]\n'
                                'legion.workspace = true\n').encode()
        self.files['Cargo.toml'] += (b'[workspace]\nmembers = ["tests", "apps/adventure", "apps/explorer"]\n'
                                     b'default-members = ["."]\nresolver = "3"\n[workspace.lints]\n'
                                     b'[workspace.package]\nversion = "1.0.0"\nedition = "2024"\n')
        self.files['Cargo.toml'] += ('[workspace.dependencies.legion]\n' + ''.join(
            f'{k} = "{v}"\n' for k, v in LEGION.items())).encode()
        self.files['Cargo.lock'] = (''.join(f'[[package]]\nname = "{name}"\nversion = "1.0.0"\n'
                                            'dependencies = ["bsgbryan-legion"]\n' for name in MANIFESTS.values())
                                    + '[[package]]\n' + ''.join(f'{k} = "{v}"\n' for k, v in LOCKED.items())).encode()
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
        for path in MANIFESTS:
            good = self.files[path].decode()
            self.assertIsNone(check_file(path, entry, good.encode()))
            for bad in ['[package]', good.replace(DUAL, 'MIT'), good.replace('publish = false', 'publish = true'),
                        good.replace('[package]', '[package]\nlicense-file = "other"'),
                        good.replace('[package]', '[other]')]:
                self.assertEqual(check_file(path, entry, bad.encode()),
                                 'review package licensing and workspace boundaries')

    def test_workspace_boundaries(self):
        root = self.files['Cargo.toml']
        for bad in [root.replace(b'"tests"', b'"*"'), root.replace(b'["."]', b'["tests"]'),
                    root.replace(b', "apps/explorer"', b''), root.replace(b'apps/adventure', b'apps/other'),
                    root + b'license = "MIT"', root.replace(b'"3"', b'"2"')]:
            self.files['Cargo.toml'] = bad
            self.assertEqual(self.scan(self.paths), ['Cargo.toml: review workspace membership and defaults'])
        self.files['Cargo.toml'] = root
        self.files['tests/Cargo.toml'] += b'[workspace]'
        self.assertEqual(self.scan(self.paths), ['tests/Cargo.toml: unexpected nested workspace'])

    def test_legion_pin_and_edges(self):
        for path, old in [('Cargo.toml', REV), ('Cargo.lock', REV), ('Cargo.lock', 'bsgbryan-legion'),
                          ('tests/Cargo.toml', 'legion.workspace')]:
            with self.subTest(path=path, old=old):
                original = self.files[path]
                self.files[path] = original.replace(old.encode(), b'unreviewed', 1)
                self.assertEqual(len(self.scan(self.paths)), 1)
                self.files[path] = original
        self.assertEqual(self.scan(self.paths), [])

    def test_workspace_lock_stress_and_recovery(self):
        lock = self.files['Cargo.lock']
        for bad in [lock.replace(b'host-tests', b'other'), lock.replace(b'1.0.0', b'2.0.0', 1),
                    lock + b'dependencies = ["hos"]', lock * 1000]:
            self.files['Cargo.lock'] = bad
            self.assertEqual(self.scan(self.paths), ['Cargo.lock: review dependency provenance and distribution notices'])
        self.files['Cargo.lock'] = lock
        self.assertEqual(self.scan(self.paths), [])

    def test_retired_policy(self):
        for policy in ('**None at this revision.**', POLICY.replace(DUAL, 'MIT'), POLICY.replace('No separate', 'Separate')):
            self.files['LICENSING.md'] = policy.encode()
            self.assertEqual(self.scan(self.paths), ['LICENSING.md: review component designations and package terms'])
        self.files['LICENSING.md'] = POLICY.encode()
        self.assertEqual(self.scan(self.paths), [])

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
