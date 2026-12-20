# SPDX-License-Identifier: MIT OR Apache-2.0
"""Exercise the BSP guards through Cargo, including feature resolution."""

import itertools
import json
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


class BoardSelection(unittest.TestCase):
    def assert_rejected(self, expected, *features):
        result = check_kernel(*features)
        self.assertNotEqual(result.returncode, 0, 'Cargo accepted an invalid BSP selection')
        errors = []
        for line in result.stdout.splitlines():
            event = json.loads(line)
            if event['reason'] != 'compiler-message':
                continue
            diagnostic = event['message']
            if diagnostic['level'] == 'error':
                files = [span['file_name'] for span in diagnostic['spans'] if span['is_primary']]
                errors.append((files, diagnostic['message']))
        # Reject unrelated build failures and cascades of kernel errors.
        self.assertEqual(errors, [(['build.rs'], expected)], result.stderr)

    def test_no_board(self):
        self.assert_rejected('No BSP selected. Enable exactly one of `bsp_rpi3` or `bsp_rpi4`.')

    def test_conflicting_boards(self):
        self.assert_rejected('Conflicting BSPs. Enable only one of `bsp_rpi3` or `bsp_rpi4`.',
                             'bsp_rpi3', 'bsp_rpi4')

    def test_adventure_requires_exclusive_storage(self):
        for feature in ('sim_test', 'fs_test', 'block_test'):
            with self.subTest(feature=feature):
                self.assert_rejected('Adventure requires exclusive simulation and SD access; disable sim_test, fs_test and block_test.',
                                     'bsp_rpi3', 'adventure', feature)

    def test_service_images_have_no_unexpected_diagnostics(self):
        features = ('io_test', 'block_test', 'fs_test', 'ecs_test', 'simulation', 'sim_test', 'graphics', 'adventure')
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
        for value, bound, expected in [('Request', 'Send', []), ("World<'static>", 'Send', ['E0277']),
                                       ("World<'static>", 'Sync', ['E0277'])]:
            with self.subTest(value=value, bound=bound), tempfile.TemporaryDirectory() as output:
                probe = f'\n#[test] fn probe() {{ fn require<T: {bound}>() {{}} require::<ecs::{value}>(); }}'
                result = subprocess.run(
                    ['rustc', '--edition=2024', '--test', '--emit=metadata', '--error-format=json',
                     '-D', 'warnings', '--out-dir', output, '-'], cwd=tests, input=source + probe,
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
            self.assertEqual([pkg['name'] for pkg in json.loads(result.stdout)['packages']], ['hos'])

    def test_each_board_alone(self):
        for board in ('bsp_rpi3', 'bsp_rpi4'):
            with self.subTest(board=board):
                result = check_kernel(board)
                self.assertEqual(result.returncode, 0, result.stderr + result.stdout)


if __name__ == '__main__':
    unittest.main()
