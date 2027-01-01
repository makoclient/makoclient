#!/usr/bin/env python3
"""Runs tools/publish-updates.ps1 in a copy of the folders it uses, against a local server and with a wrangler and gh
that only write down what they were asked. Nothing is published. Needs PowerShell 7 (pwsh)."""
import base64
import http.server
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import threading
import unittest

ROOT = Path(__file__).resolve().parent.parent
PWSH = shutil.which('pwsh')
MIB = 1024 * 1024
KEY, OTHER_KEY = b'\1' * 8, b'\2' * 8


def signature(number):
    packed = base64.b64encode(b'ED' + number + bytes(64)).decode()
    return base64.b64encode(f'untrusted comment: test\n{packed}\ntrusted comment: x\nAAAA\n'.encode()).decode()


@unittest.skipUnless(PWSH, 'pwsh is not installed')
class Publish(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix='mako-publish-test-'))
        self.addCleanup(shutil.rmtree, self.root, ignore_errors=True)
        (self.root / 'tools').mkdir()
        shutil.copy(ROOT / 'tools/publish-updates.ps1', self.root / 'tools')
        self.site = self.root / 'live'
        self.site.mkdir()
        self.failing = set()
        test = self

        class Handler(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, directory=str(test.site), **kwargs)

            def do_GET(self):
                if self.path in test.failing:
                    self.send_error(503)
                else:
                    super().do_GET()

            def log_message(self, *args):
                pass

        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.url = f'http://127.0.0.1:{server.server_address[1]}'
        self.log = self.root / 'commands.log'
        self.bin = self.root / 'bin'
        self.bin.mkdir()
        for name in ('npx', 'gh'):
            if os.name == 'nt':
                (self.bin / f'{name}.cmd').write_text(f'@echo {name} %*>>"{self.log}"\n@exit /b 0\n')
            else:
                (self.bin / name).write_text(f'#!/bin/sh\necho "{name} $*" >> "{self.log}"\n')
                (self.bin / name).chmod(0o755)
        self.put_live('stable', '0.1.35')

    def manifest(self, folder, channel, version, number=KEY, installer_size=1000):
        name = f'MakoClient-{version}-windows-x64-setup.exe'
        entry = {'signature': signature(number), 'url': f'{self.url}/{channel}/{version}/{name}'}
        folder.mkdir(parents=True, exist_ok=True)
        (folder / 'latest.json').write_text(json.dumps({
            'version': version, 'notes': '', 'pub_date': '2026-12-23T23:16:32Z',
            'platforms': {'windows-x86_64': entry, 'windows-x86_64-nsis': entry}}))
        return name, bytes(installer_size)

    def put_live(self, channel, version):
        name, data = self.manifest(self.site / channel, channel, version)
        (self.site / channel / version).mkdir()
        (self.site / channel / version / name).write_bytes(data)

    def build(self, channel='experimental', version='0.2.0', **kwargs):
        release = self.root / '.local/release-slint' / channel / version
        name, data = self.manifest(release, channel, version, **kwargs)
        (release / name).write_bytes(data)
        (release / f'{name}.sig').write_text(signature(KEY))
        (release / name.replace('-setup.exe', '.zip')).write_bytes(bytes(30 * MIB))
        (release / 'SHA256SUMS-windows').write_text('sums\n')

    def publish(self, channel='experimental', version='0.2.0'):
        env = {**os.environ, 'PATH': f'{self.bin}{os.pathsep}{os.environ["PATH"]}'}
        result = subprocess.run([PWSH, '-NoProfile', '-File', str(self.root / 'tools/publish-updates.ps1'), '-Channel',
                                 channel, '-Version', version, '-BaseUrl', self.url],
                                capture_output=True, text=True, env=env, timeout=120)
        return result, self.log.read_text() if self.log.is_file() else ''

    def published(self):
        site = self.root / '.local/updates-site'
        return sorted(path.relative_to(site).as_posix() for path in site.rglob('*') if path.is_file())

    def refused(self, reason, **kwargs):
        result, commands = self.publish(**kwargs)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn(reason, ' '.join((result.stdout + result.stderr).replace('|', ' ').split()))
        self.assertNotIn('deploy', commands)

    def test_experimental_keeps_stable_and_leaves_the_large_zip_out(self):
        self.build()
        result, commands = self.publish()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('deploy', commands)
        self.assertNotIn('gh ', commands)
        self.assertEqual(self.published(), [
            '_headers',
            'experimental/0.2.0/MakoClient-0.2.0-windows-x64-setup.exe',
            'experimental/0.2.0/MakoClient-0.2.0-windows-x64-setup.exe.sig',
            'experimental/0.2.0/SHA256SUMS-windows',
            'experimental/latest.json',
            'stable/0.1.35/MakoClient-0.1.35-windows-x64-setup.exe',
            'stable/latest.json'])
        kept = json.loads((self.root / '.local/updates-site/stable/latest.json').read_text(encoding='utf-8-sig'))
        self.assertEqual(kept, json.loads((self.site / 'stable/latest.json').read_text()))

    def test_stable_gets_the_files_that_experimental_tried(self):
        self.build()
        self.put_live('experimental', '0.2.0')
        result, commands = self.publish('stable')
        self.assertEqual(result.returncode, 0, result.stderr)
        manifest = json.loads((self.root / '.local/updates-site/stable/latest.json').read_text())
        url = manifest['platforms']['windows-x86_64-nsis']['url']
        self.assertEqual(url, f'{self.url}/stable/0.2.0/MakoClient-0.2.0-windows-x64-setup.exe')
        self.assertIn('stable/0.2.0/MakoClient-0.2.0-windows-x64-setup.exe', self.published())
        self.assertIn('experimental/0.2.0/MakoClient-0.2.0-windows-x64-setup.exe', self.published())
        self.assertIn('MakoClient-0.2.0-windows-x64.zip', commands)

    def test_nothing_is_published_while_the_other_channel_cannot_be_read(self):
        self.build()
        self.failing.add('/stable/latest.json')
        self.refused('Cannot read the live stable channel')

    def test_a_release_with_another_key_is_refused(self):
        self.build(number=OTHER_KEY)
        self.refused('signed with another key')

    def test_an_installer_over_the_limit_is_refused(self):
        self.build(installer_size=25 * MIB + 1)
        self.refused('larger than 25 MiB')

    def test_a_missing_build_is_refused(self):
        self.refused('Build it first')


if __name__ == '__main__':
    unittest.main()
