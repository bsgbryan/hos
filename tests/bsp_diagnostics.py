# SPDX-License-Identifier: MIT OR Apache-2.0
"""Exercise the BSP guards through Cargo, including feature resolution."""

import itertools
import json
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path


def check_kernel(*features):
    command = ['cargo', 'check', '--locked', '--bin', 'kernel', '--message-format=json',
               '--target', 'aarch64-unknown-none-softfloat']
    if features:
        command.extend(['--features', ','.join(features)])
    return subprocess.run(command, cwd=Path(__file__).resolve().parents[1],
                          capture_output=True, text=True, timeout=60, check=False)


def legion_source():
    metadata = subprocess.check_output(['cargo', 'metadata', '--locked', '--format-version', '1'],
                                       cwd=Path(__file__).resolve().parents[1], timeout=60)
    core, = (p for p in json.loads(metadata)['packages'] if p['name'] == 'bsgbryan-legion')
    return Path(core['manifest_path']).parent / 'src/lib.rs'


class EditorChecks(unittest.TestCase):
    root = Path(__file__).resolve().parents[1]

    def command(self, board=None):
        settings = json.loads((self.root / '.zed/settings.json').read_text())
        options = settings['lsp']['rust-analyzer']['initialization_options']
        self.assertEqual(options['cargo']['target'], 'aarch64-unknown-none-softfloat')
        selected = [f[4:] for f in options['cargo']['features'] if f.startswith('bsp_')]
        self.assertIn(selected, (['rpi3'], ['rpi4']))
        command = options['check']['overrideCommand']
        self.assertEqual([arg for arg in command if arg.startswith('BSP=')], [f'BSP={selected[0]}'])
        if board is not None:
            return [f'BSP={board}' if arg.startswith('BSP=') else arg for arg in command]
        return command

    def test_editor_checks_kernel_and_every_host_harness(self):
        expected = {p.stem for p in (self.root / 'tests').glob('*.rs')}
        for board in ('rpi3', 'rpi4'):
            with self.subTest(board=board):
                result = subprocess.run(self.command(board), cwd=self.root, capture_output=True, text=True,
                                        timeout=60, check=False)
                self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
                events = list(map(json.loads, result.stdout.splitlines()))
                self.assertFalse([e for e in events if e['reason'] == 'compiler-message'])
                targets = [e for e in events if e['reason'] == 'compiler-artifact'
                           and e['target']['kind'] != ['custom-build']]
                libraries = [e for e in targets if e['target']['kind'] == ['lib']]
                self.assertEqual([e['target']['name'] for e in libraries], ['legion', 'legion'])
                self.assertCountEqual(['aarch64-unknown-none-softfloat' in Path(e['filenames'][0]).parts
                                       for e in libraries], [True, False])
                targets = [e for e in targets if e not in libraries]
                self.assertEqual({e['target']['name'] for e in targets if e['profile']['test']}, expected)
                self.assertEqual([e['target']['name'] for e in targets if not e['profile']['test']], ['kernel'])
                for event in targets:
                    self.assertIn('bsp_' + board, event['features'])
                    self.assertEqual('aarch64-unknown-none-softfloat' in Path(event['filenames'][0]).parts,
                                     not event['profile']['test'])

    def test_editor_reports_both_failures_in_one_pass(self):
        # Never inject deliberate compiler failures into the working tree.
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / 'hos'
            root.mkdir()
            for name in ('Makefile', 'Cargo.toml', 'Cargo.lock'):
                shutil.copyfile(self.root / name, root / name)
            (root / 'src').mkdir()
            (root / 'tests').mkdir()
            (root / 'src/main.rs').write_text(
                '//! Diagnostic probe.\n#![no_std]\n#![no_main]\n'
                '#[panic_handler] fn panic(_: &core::panic::PanicInfo) -> ! { loop {} }\n'
                'compile_error!("kernel probe");\n')
            shutil.copyfile(self.root / 'build.rs', root / 'build.rs')
            for member in ('tests', 'apps/adventure', 'apps/explorer'):
                (root / member).mkdir(parents=True, exist_ok=True)
                shutil.copyfile(self.root / member / 'Cargo.toml', root / member / 'Cargo.toml')
            for harness in (self.root / 'tests').glob('*.rs'):
                probe = 'compile_error!("host probe");\n' if harness.name == 'unit.rs' else ''
                (root / 'tests' / harness.name).write_text(probe)
            result = subprocess.run(self.command(), cwd=root, capture_output=True, text=True,
                                    timeout=60, check=False)
            self.assertNotEqual(result.returncode, 0)
            messages = [e['message']['message'] for e in map(json.loads, result.stdout.splitlines())
                        if e['reason'] == 'compiler-message' and e['message']['level'] in ('warning', 'error')]
            self.assertCountEqual(messages, ['kernel probe', 'host probe'], result.stderr)


class BoardSelection(unittest.TestCase):
    def assert_rejected(self, expected, *features):
        result = check_kernel(*features)
        self.assertNotEqual(result.returncode, 0, 'Cargo accepted an invalid feature selection')
        errors = []
        for line in result.stdout.splitlines():
            event = json.loads(line)
            if event['reason'] != 'compiler-message':
                continue
            diagnostic = event['message']
            self.assertNotEqual(diagnostic['level'], 'warning', diagnostic['message'])
            if diagnostic['level'] == 'error':
                files = [span['file_name'] for span in diagnostic['spans'] if span['is_primary']]
                errors.append((files, diagnostic['message']))
        # Reject unrelated build failures and cascades of kernel errors.
        self.assertEqual(errors, [(['build.rs'], expected)], result.stderr)

    def test_exclusive_lab_images(self):
        modes = ('handoff', 'uart_trial', 'frame_trial')
        for pair in itertools.combinations(modes, 2):
            self.assert_rejected('Physical diagnostics require an exclusive serial image.', 'bsp_rpi3', *pair)
        for mode in (*modes, 'frame_stress'):
            for feature in ('memory_test', 'io_test', 'simulation', 'desktop', 'explorer', 'scheduler_test'):
                self.assert_rejected('Physical diagnostics require an exclusive serial image.',
                                     'bsp_rpi3', mode, feature)

    def test_no_board(self):
        self.assert_rejected('No BSP selected. Enable exactly one of `bsp_rpi3` or `bsp_rpi4`.')

    def test_conflicting_boards(self):
        self.assert_rejected('Conflicting BSPs. Enable only one of `bsp_rpi3` or `bsp_rpi4`.',
                             'bsp_rpi3', 'bsp_rpi4')

    def test_native_board_guards(self):
        for features, expected in [([], 'No BSP selected. Enable exactly one of `bsp_rpi3` or `bsp_rpi4`.'),
                                   (['--features', 'bsp_rpi3,bsp_rpi4'],
                                    'Conflicting BSPs. Enable only one of `bsp_rpi3` or `bsp_rpi4`.')]:
            with self.subTest(features=features):
                result = subprocess.run(['cargo', 'check', '--locked', '-p', 'hos-host-tests', '--tests',
                                         '--target', 'host-tuple', '--message-format=json', *features],
                                        cwd=Path(__file__).resolve().parents[1], capture_output=True,
                                        text=True, timeout=60, check=False)
                self.assertNotEqual(result.returncode, 0)
                messages = [event['message']['message'] for event in map(json.loads, result.stdout.splitlines())
                            if event['reason'] == 'compiler-message' and event['message']['level'] in ('warning', 'error')]
                self.assertEqual(messages, [expected], result.stderr)

    def test_adventure_requires_exclusive_storage(self):
        for feature in ('sim_test', 'fs_test', 'block_test'):
            with self.subTest(feature=feature):
                self.assert_rejected('Adventure requires exclusive simulation and SD access; disable sim_test, fs_test and block_test.',
                                     'bsp_rpi3', 'adventure', feature)

    def test_explorer_requires_exclusive_console_and_storage(self):
        for feature in ('simulation', 'graphics', 'adventure', 'sim_test', 'fs_test', 'block_test', 'io_test', 'scheduler_test'):
            with self.subTest(feature=feature):
                self.assert_rejected('Explorer requires exclusive console and storage access; disable simulation and conflicting test images.',
                                     'bsp_rpi3', 'explorer', feature)

    def test_desktop_combines_adventure_and_writable_explorer(self):
        for board in ('bsp_rpi3', 'bsp_rpi4'):
            with self.subTest(board=board):
                result = check_kernel(board, 'desktop')
                self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
                events = list(map(json.loads, result.stdout.splitlines()))
                self.assertFalse([e for e in events if e['reason'] == 'compiler-message'])
                kernels = [set(e['features']) for e in events if e['reason'] == 'compiler-artifact'
                           and e['target']['name'] == 'kernel' and e['target']['kind'] == ['bin']]
                self.assertEqual(kernels, [{'default', board, 'desktop', 'adventure', 'graphics',
                                            'simulation', 'writable', 'explorer'}])

    def test_desktop_excludes_diagnostic_images(self):
        diagnostics = ('exception_test', 'timer_test', 'scheduler_test', 'memory_test', 'smp_test',
                       'channel_test', 'io_test', 'block_test', 'fs_test', 'ecs_test', 'sim_test')
        for board, feature in itertools.product(('bsp_rpi3', 'bsp_rpi4'), diagnostics):
            with self.subTest(board=board, feature=feature):
                self.assert_rejected('Desktop owns the console, display and storage; disable diagnostic images.',
                                     board, 'desktop', feature)

    def test_service_images_have_no_unexpected_diagnostics(self):
        features = ('handoff', 'uart_trial', 'frame_trial', 'frame_stress', 'io_test', 'block_test', 'fs_test', 'ecs_test', 'simulation', 'sim_test', 'graphics', 'adventure', 'explorer')
        for board, feature in itertools.product(('bsp_rpi3', 'bsp_rpi4'), features):
            with self.subTest(board=board, feature=feature):
                result = check_kernel(board, feature)
                self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
                messages = [event['message']['message'] for event in map(json.loads, result.stdout.splitlines())
                            if event['reason'] == 'compiler-message'
                            and event['message']['level'] in ('warning', 'error')]
                self.assertEqual(messages, [])

    def test_ecs_requests_cross_cores_but_world_cannot(self):
        # Reuse the host crate so the type checks use the real dispatcher and stores.
        tests = Path(__file__).resolve().parent
        source = (tests / 'unit.rs').read_text()
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        library = Path(temp.name) / 'liblegion.rlib'
        subprocess.run(['rustc', '--edition=2024', '-D', 'warnings', '--crate-type', 'rlib', '--crate-name',
                        'legion', legion_source(), '-o', library], check=True, timeout=60)
        for value, bound, expected in [('Request', 'Send', []), ("Runner<'static>", 'Send', ['E0277']),
                                       ("Runner<'static>", 'Sync', ['E0277']), ("World<'static>", 'Send', ['E0277']),
                                       ("World<'static>", 'Sync', ['E0277'])]:
            with self.subTest(value=value, bound=bound), tempfile.TemporaryDirectory() as output:
                probe = f'\n#[test] fn probe() {{ fn require<T: {bound}>() {{}} require::<ecs::{value}>(); }}'
                result = subprocess.run(
                    ['rustc', '--edition=2024', '--test', '--emit=metadata', '--error-format=json',
                     '-D', 'warnings', '--extern', f'legion={library}', '--out-dir', output, '-'], cwd=tests, input=source + probe,
                    capture_output=True, text=True, timeout=60, check=False)
                errors = [event for event in map(json.loads, result.stderr.splitlines())
                          if event['level'] in ('warning', 'error') and event['spans']]
                self.assertEqual([e['code']['code'] for e in errors], expected, result.stderr)
                self.assertEqual(result.returncode == 0, not expected, result.stderr)
                if expected:
                    self.assertIn(bound, errors[0]['rendered'])

    def test_kernel_dependency_budget(self):
        for board in ('bsp_rpi3', 'bsp_rpi4'):
            result = subprocess.run(['cargo', 'metadata', '--offline', '--locked', '--format-version', '1',
                                     '--features', board, '--filter-platform', 'aarch64-unknown-none-softfloat'],
                                    cwd=Path(__file__).resolve().parents[1], capture_output=True,
                                    text=True, timeout=30, check=True)
            self.assertEqual(result.stderr, '')
            metadata = json.loads(result.stdout)
            packages = {pkg['name']: pkg for pkg in metadata['packages']}
            core = packages.pop('bsgbryan-legion')
            self.assertEqual(core['version'], '0.1.0')
            self.assertEqual(core['license'], 'MIT OR Apache-2.0')
            self.assertEqual(core['dependencies'], [])
            self.assertEqual(core['source'], 'git+https://github.com/bsgbryan/legion?rev='
                             '58e3a396032e735eb9a30bcf1e20c832aaa27181#58e3a396032e735eb9a30bcf1e20c832aaa27181')
            self.assertEqual([(t['kind'], t['name']) for t in core['targets']], [(['lib'], 'legion')])
            self.assertCountEqual(packages, ['hos', 'hos-host-tests', 'hos-adventure', 'hos-explorer'])
            self.assertEqual(metadata['workspace_default_members'], [packages['hos']['id']])
            self.assertCountEqual(metadata['workspace_members'], [pkg['id'] for pkg in packages.values()])
            self.assertEqual(len({pkg['version'] for pkg in packages.values()}), 1)
            for pkg in packages.values():
                self.assertEqual(len(pkg['dependencies']), 1)
                dep = pkg['dependencies'][0]
                self.assertEqual((dep['name'], dep['rename'], dep['req'], dep['source'], dep['kind']),
                                 ('bsgbryan-legion', 'legion', '=0.1.0', core['source'].split('#')[0], None))
                self.assertEqual(pkg['license'], 'MIT OR Apache-2.0')
                self.assertEqual(pkg['publish'], [])
                kinds = {'test', 'custom-build'} if pkg['name'] == 'hos-host-tests' else {'bin', 'custom-build'}
                self.assertEqual({kind for target in pkg['targets'] for kind in target['kind']}, kinds)

    def test_application_images(self):
        for app, board in itertools.product(('adventure', 'explorer', 'writable'), ('bsp_rpi3', 'bsp_rpi4')):
            name = 'hos-explorer' if app == 'writable' else 'hos-' + app
            command = ['cargo', 'check', '--locked', '-p', name, '--bin', name, '--message-format=json',
                       '--target', 'aarch64-unknown-none-softfloat', '--features', board]
            if app == 'writable':
                command.extend(['--features', 'writable'])
            with self.subTest(app=app, board=board):
                result = subprocess.run(command, cwd=Path(__file__).resolve().parents[1], capture_output=True,
                                        text=True, timeout=60, check=True)
                events = list(map(json.loads, result.stdout.splitlines()))
                self.assertFalse([e for e in events if e['reason'] == 'compiler-message'])
                binaries = [e for e in events if e['reason'] == 'compiler-artifact' and e['target']['kind'] == ['bin']]
                self.assertEqual([e['target']['name'] for e in binaries], [name])
                expected = {'default', app, board}
                if app == 'writable':
                    expected.add('explorer')
                if app == 'adventure':
                    expected.update(('simulation', 'graphics'))
                self.assertEqual(set(binaries[0]['features']), expected)

    def test_each_board_alone(self):
        for board in ('bsp_rpi3', 'bsp_rpi4'):
            with self.subTest(board=board):
                result = check_kernel(board)
                self.assertEqual(result.returncode, 0, result.stderr + result.stdout)


if __name__ == '__main__':
    unittest.main()
