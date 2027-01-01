#!/usr/bin/env python3
"""Checks tools/package-launcher-slint.py with fake binaries: file names, the installed file set and the AppDir layout.

The NSIS installer is compiled when makensis is installed (the test is skipped otherwise); it is not run.
"""
import argparse
import base64
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import zipfile

ROOT = Path(__file__).resolve().parent.parent
TOOL = ROOT / 'tools/package-launcher-slint.py'
VERSION = json.loads((ROOT / 'crates/mako-launcher/tauri.conf.json').read_text())['version']


FEED = 'https://updates.example.test/{channel}/latest.json?target={{target}}&arch={{arch}}'
KEY, OTHER_KEY = b'\1' * 8, b'\2' * 8


def load_tool():
    spec = importlib.util.spec_from_file_location('package_launcher_slint', TOOL)
    tool = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(tool)
    return tool


def minisign(number, size, comment=''):
    """The shape of a Tauri key or signature file with the given key number. It signs nothing."""
    packed = base64.b64encode(b'Ed' + number + bytes(size)).decode()
    return base64.b64encode(f'untrusted comment: test\n{packed}\n{comment}'.encode()).decode()


PUBKEY = minisign(KEY, 32)


def signature(number, version):
    return minisign(number, 64, f'trusted comment: timestamp:1\tfile:setup.exe\tversion:{version}\nAAAA\n')


def windows_program(*dlls):
    """A 64-bit PE file with nothing but an import table."""
    names, table = b'', b''
    for dll in dlls:
        table += struct.pack('<5I', 0, 0, 0, 0x1000 + 20 * (len(dlls) + 1) + len(names), 0)
        names += dll.encode() + b'\0'
    body = table + bytes(20) + names
    optional = struct.pack('<H', 0x20b) + bytes(110) + bytes(8) + struct.pack('<II', 0x1000, len(table)) + bytes(112)
    section = b'.rdata\0\0' + struct.pack('<4I', len(body), 0x1000, len(body), 0x400) + bytes(16)
    header = b'MZ' + bytes(58) + struct.pack('<I', 64) + b'PE\0\0'
    header += struct.pack('<HH12xHH', 0x8664, 1, len(optional), 0) + optional + section
    return header.ljust(0x400, b'\0') + body


def run(*args, **kwargs):
    return subprocess.run([sys.executable, str(TOOL), *map(str, args)], check=True, capture_output=True, text=True,
                          **kwargs)


class Packaging(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix='mako-package-test-'))
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)

    def fake(self, name, content):
        path = self.dir / name
        path.write_bytes(content)
        return path

    @unittest.skipUnless(shutil.which('makensis'), 'makensis is not installed')
    def test_windows_installer_and_zip_hold_the_same_files(self):
        launcher = self.fake('launcher.exe', b'MZ launcher')
        client = self.fake('client.exe', b'MZ client')
        v3 = self.fake('client-v3.exe', b'MZ client v3')
        run('windows', '--launcher', launcher, '--client', client, '--client-v3', v3, '--arch', 'x64',
            '--out', self.dir / 'out')
        name = f'MakoClient-{VERSION}-windows-x64'
        setup = self.dir / 'out' / f'{name}-setup.exe'
        self.assertGreater(setup.stat().st_size, 10_000)
        with zipfile.ZipFile(self.dir / 'out' / f'{name}.zip') as archive:
            names = sorted(archive.namelist())
            self.assertEqual(archive.read('mako-launcher.exe'), b'MZ launcher')
        self.assertEqual(names, ['THIRD_PARTY_NOTICES.md', 'mako-client-v3.exe', 'mako-client.exe',
                                 'mako-launcher.exe'])

    def test_windows_refuses_a_file_that_is_not_an_executable(self):
        launcher = self.fake('launcher.exe', b'not an exe')
        client = self.fake('client.exe', b'MZ client')
        with self.assertRaises(subprocess.CalledProcessError):
            run('windows', '--launcher', launcher, '--client', client, '--arch', 'x64', '--out', self.dir / 'out')

    @unittest.skipUnless(os.name == 'posix', 'its stand-in for appimagetool is a script')
    def test_linux_appdir_layout(self):
        launcher = self.fake('launcher', b'\x7fELF launcher')
        client = self.fake('client', b'\x7fELF client')
        log = self.dir / 'tool.log'
        tool = self.dir / 'appimagetool'
        tool.write_text(
            '#!/bin/sh\n'
            f'echo "$ARCH $@" > "{log}"\n'
            'find "$2" -printf "%P\\n" | sort >> ' + f'"{log}"\n'
            'cp "$2/AppRun" "$3"\n')
        tool.chmod(0o755)
        run('linux', '--launcher', launcher, '--client', client, '--arch', 'x86_64', '--appimagetool', tool,
            '--out', self.dir / 'out')
        image = self.dir / 'out' / f'MakoClient-{VERSION}-linux-x86_64.AppImage'
        self.assertTrue(image.is_file())
        self.assertTrue(image.stat().st_mode & stat.S_IXUSR)
        lines = log.read_text().splitlines()
        self.assertTrue(lines[0].startswith('x86_64 '))
        entries = set(lines[1:])
        for expected in ('AppRun', '.DirIcon', 'mako-launcher.desktop', 'mako-launcher.png', 'usr/bin/mako-launcher',
                         'usr/bin/mako-client'):
            self.assertIn(expected, entries)

    @unittest.skipUnless(os.name == 'posix', 'needs a Linux shell')
    def test_apprun_drops_the_paths_of_the_appimage_that_started_it(self):
        appdir = self.dir / 'AppDir'
        (appdir / 'usr/bin').mkdir(parents=True)
        shutil.copy(ROOT / 'crates/mako-launcher-slint/packaging/linux/AppRun', appdir)
        launcher = appdir / 'usr/bin/mako-launcher'
        launcher.write_text('#!/bin/sh\nenv\necho "args=$*"\n')
        launcher.chmod(0o755)
        old = '/tmp/.mount_MakoAB'
        env = {'PATH': os.environ['PATH'], 'LD_LIBRARY_PATH': f'{old}/usr/lib:/opt/lib:{old}/lib',
               'XDG_DATA_DIRS': f'{old}/usr/share:/usr/share', 'GDK_PIXBUF_MODULE_FILE': f'{old}/loaders.cache',
               'GIO_EXTRA_MODULES': '/tmp/appimage_extracted_ab/gio', 'APPDIR': '/tmp/.mount_MakoCD', 'KEPT': 'a * b'}
        out = subprocess.run([appdir / 'AppRun', '--one'], env=env, check=True, capture_output=True, text=True).stdout
        seen = dict(line.split('=', 1) for line in out.splitlines())
        self.assertEqual({name: seen.get(name) for name in env},
                         {**env, 'LD_LIBRARY_PATH': '/opt/lib', 'XDG_DATA_DIRS': '/usr/share',
                          'GDK_PIXBUF_MODULE_FILE': None, 'GIO_EXTRA_MODULES': None})
        self.assertEqual(seen['args'], '--one')

    @unittest.skipUnless(os.name == 'posix', 'its stand-in for appimagetool is a script')
    def test_dev_linux_image_has_its_own_name_and_desktop_entry(self):
        launcher = self.fake('launcher', b'\x7fELF launcher')
        client = self.fake('client', b'\x7fELF client')
        copy = self.dir / 'desktop-copy'
        tool = self.dir / 'appimagetool'
        tool.write_text(f'#!/bin/sh\ncp "$2/mako-launcher.desktop" "{copy}"\ncp "$2/AppRun" "$3"\n')
        tool.chmod(0o755)
        run('linux', '--launcher', launcher, '--client', client, '--arch', 'x86_64', '--appimagetool', tool,
            '--dev', '--out', self.dir / 'out')
        self.assertTrue((self.dir / 'out' / f'MakoClient-Dev-{VERSION}-linux-x86_64.AppImage').is_file())
        self.assertFalse((self.dir / 'out' / f'MakoClient-{VERSION}-linux-x86_64.AppImage').exists())
        lines = copy.read_text().splitlines()
        self.assertIn('Name=Mako Launcher Dev', lines)
        self.assertIn('Exec=mako-launcher', lines)

    def test_dev_refuses_release(self):
        launcher = self.fake('launcher', b'\x7fELF launcher')
        client = self.fake('client', b'\x7fELF client')
        for command in ('windows', 'linux'):
            with self.assertRaises(subprocess.CalledProcessError) as raised:
                run(command, '--launcher', launcher, '--client', client, '--dev', '--release',
                    '--out', self.dir / 'out')
            self.assertIn('never published', raised.exception.stderr)

    @unittest.skipUnless(shutil.which('makensis'), 'makensis is not installed')
    def test_dev_windows_installer_and_zip_have_dev_names(self):
        launcher = self.fake('launcher.exe', b'MZ launcher')
        client = self.fake('client.exe', b'MZ client')
        run('windows', '--launcher', launcher, '--client', client, '--arch', 'x64', '--dev',
            '--out', self.dir / 'out')
        name = f'MakoClient-Dev-{VERSION}-windows-x64'
        self.assertGreater((self.dir / 'out' / f'{name}-setup.exe').stat().st_size, 10_000)
        self.assertTrue((self.dir / 'out' / f'{name}.zip').is_file())

    def test_dev_installer_never_touches_the_normal_install(self):
        script = (ROOT / 'crates/mako-launcher-slint/packaging/windows/installer.nsi').read_text()
        self.assertIn('!ifndef DEV\n; Removes the per-user', script)
        self.assertIn('!ifndef DEV\n  Call RemoveOldInstall\n!endif', script)
        self.assertEqual(script.count('taskkill'), 2)
        self.assertIn('!ifndef DEV\n  ${If} $UpdateMode = 1\n    nsExec::Exec \'taskkill', script)
        self.assertIn('!ifndef DEV\n  nsExec::Exec \'taskkill', script)

    def sign(self, tool, written, variables):
        artifact = self.fake('setup.exe', b'MZ')

        def signer(command, **_):
            self.fake('setup.exe.sig', written.encode())

        settings = {'TAURI_SIGNING_PRIVATE_KEY_PASSWORD': 'made-up', 'MAKO_UPDATE_PUBKEY': PUBKEY, **variables}
        with mock.patch.dict(os.environ, settings), mock.patch.object(tool.subprocess, 'run', signer) as _, \
                mock.patch.object(tool, 'run', wraps=tool.run) as started:
            tool.sign(artifact, VERSION)
        return [str(part) for part in started.call_args.args[0]], started.call_args.kwargs['env']

    def test_only_signing_sees_the_signing_key(self):
        tool = load_tool()
        variables = {'TAURI_SIGNING_PRIVATE_KEY': 'made-up', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD': 'made-up'}
        with mock.patch.dict(os.environ, variables), mock.patch.object(tool.subprocess, 'run') as started:
            tool.run(['cargo', 'build'], cwd=ROOT)
            build = started.call_args.kwargs['env']
            self.assertFalse([name for name in tool.build_environment(argparse.Namespace(command='linux', target=None))
                              if name.startswith('TAURI_SIGNING')])
        self.assertFalse([name for name in build if name.startswith('TAURI_SIGNING')])
        self.assertEqual(build.get('PATH'), os.environ.get('PATH'))
        command, sign = self.sign(tool, signature(KEY, VERSION), {'TAURI_SIGNING_PRIVATE_KEY': 'made-up'})
        self.assertEqual({name: sign[name] for name in variables}, variables)
        self.assertNotIn('made-up', command)
        # As long as a real key, and longer than a file name may be.
        command, sign = self.sign(tool, signature(KEY, VERSION), {'TAURI_SIGNING_PRIVATE_KEY': 'k' * 348})
        self.assertEqual(sign['TAURI_SIGNING_PRIVATE_KEY'], 'k' * 348)
        self.assertNotIn('--private-key-path', command)

    def test_a_key_file_is_given_to_the_signer_as_a_file(self):
        key = self.fake('update.key', b'made-up')
        command, env = self.sign(load_tool(), signature(KEY, VERSION), {'TAURI_SIGNING_PRIVATE_KEY': str(key)})
        self.assertEqual(command[command.index('--private-key-path') + 1], str(key))
        self.assertNotIn('TAURI_SIGNING_PRIVATE_KEY', env)

    def test_a_signature_that_launchers_would_refuse_stops_the_release(self):
        variables = {'TAURI_SIGNING_PRIVATE_KEY': 'made-up'}
        with self.assertRaisesRegex(SystemExit, 'another key'):
            self.sign(load_tool(), signature(OTHER_KEY, VERSION), variables)
        with self.assertRaisesRegex(SystemExit, 'does not name the version'):
            self.sign(load_tool(), minisign(KEY, 64, 'trusted comment: timestamp:1\tfile:setup.exe\n'), variables)
        with self.assertRaisesRegex(SystemExit, 'not a key or signature'):
            self.sign(load_tool(), 'nonsense', variables)

    def settings(self, tool, command='windows', **changed):
        home = self.dir / 'home'
        home.mkdir(exist_ok=True)
        variables = {'MAKO_UPDATE_ENDPOINT': FEED, 'MAKO_UPDATE_PUBKEY': PUBKEY, 'TAURI_SIGNING_PRIVATE_KEY': 'made-up',
                     'HOME': str(home), 'USERPROFILE': str(home), **changed}
        args = argparse.Namespace(command=command, **({'channel': 'experimental'} if command == 'windows' else {}))
        with mock.patch.dict(os.environ, {name: value for name, value in variables.items() if value is not None}):
            for name, value in variables.items():
                if value is None:
                    os.environ.pop(name, None)
            tool.require_release_settings(args)
            return tool.release_endpoint(args), dict(os.environ)

    def test_a_release_without_update_settings_is_never_built(self):
        tool = load_tool()
        self.assertEqual(self.settings(tool)[0], 'https://updates.example.test/experimental/latest.json?target=&arch=')
        for changed, message in (
                ({'MAKO_UPDATE_PUBKEY': None}, 'MAKO_UPDATE_PUBKEY is not set'),
                ({'MAKO_UPDATE_PUBKEY': 'nonsense'}, 'not a key'),
                ({'TAURI_SIGNING_PRIVATE_KEY': None}, 'Set TAURI_SIGNING_PRIVATE_KEY'),
                ({'MAKO_UPDATE_ALLOW_INSECURE': '1'}, 'only for tests'),
                ({'MAKO_UPDATE_ENDPOINT': FEED.replace('https', 'http')}, 'not an https address'),
                ({'MAKO_UPDATE_ENDPOINT': FEED.replace('{channel}', '{{channel}}')}, 'known fields'),
                ({'MAKO_UPDATE_ENDPOINT': FEED.replace('{channel}', 'stable')}, 'needs {channel}')):
            with self.subTest(changed=changed), self.assertRaisesRegex(SystemExit, message):
                self.settings(tool, **changed)
        for name in ('MAKO_UPDATE_ENDPOINT', 'MAKO_UPDATE_PUBKEY'):
            with self.subTest(linux=name), self.assertRaisesRegex(SystemExit, f'{name} is not set'):
                self.settings(tool, 'linux', **{name: None})

    def test_windows_releases_find_the_key_pair_of_this_pc(self):
        keys = self.dir / 'home/.mako'
        keys.mkdir(parents=True)
        (keys / 'mako-update.key').write_text('made-up')
        (keys / 'mako-update.key.pub').write_text(PUBKEY + '\n')
        address, env = self.settings(load_tool(), MAKO_UPDATE_ENDPOINT=None, MAKO_UPDATE_PUBKEY=None,
                                     TAURI_SIGNING_PRIVATE_KEY=None)
        self.assertTrue(address.startswith('https://updates.makoclient.com/experimental/latest.json?'))
        self.assertEqual(env['MAKO_UPDATE_PUBKEY'], PUBKEY)
        self.assertEqual(env['TAURI_SIGNING_PRIVATE_KEY'], str(keys / 'mako-update.key'))

    def test_a_launcher_built_without_the_feed_is_refused(self):
        tool = load_tool()
        with mock.patch.dict(os.environ, {'MAKO_UPDATE_ENDPOINT': FEED, 'MAKO_UPDATE_PUBKEY': PUBKEY}):
            tool.check_update_settings(self.fake('good.exe', f'MZ {FEED} {PUBKEY}'.encode()))
            with self.assertRaisesRegex(SystemExit, 'built without this MAKO_UPDATE_ENDPOINT'):
                tool.check_update_settings(self.fake('bad.exe', f'MZ {PUBKEY}'.encode()))

    def test_a_program_that_needs_a_missing_dll_is_refused(self):
        tool = load_tool()
        program = windows_program('KERNEL32.dll', 'api-ms-win-crt-heap-l1-1-0.dll')
        self.assertEqual(tool.imported_dlls(program), ['KERNEL32.dll', 'api-ms-win-crt-heap-l1-1-0.dll'])
        self.assertEqual(tool.imported_dlls(b'MZ launcher'), [])
        tool.check_dlls(self.fake('good.exe', program))
        for name in ('VCRUNTIME140.dll', 'libstdc++-6.dll'):
            with self.subTest(name), self.assertRaisesRegex(SystemExit, 'not part of Windows'):
                tool.check_dlls(self.fake('bad.exe', windows_program('KERNEL32.dll', name)))

    def test_the_installer_removes_files_only_older_releases_had(self):
        tool = load_tool()
        files, unfiles, unlock = tool.write_nsis_includes(self.dir, self.dir, ['mako-launcher.exe', 'mako-client.exe'])
        for name in ('WebView2Loader.dll', 'mako-client-v3.exe'):
            for include in (files, unfiles):
                self.assertIn(f'Delete "$INSTDIR\\{name}"', include.read_text())
            self.assertIn(f'Push "$INSTDIR\\{name}"', unlock.read_text())
        self.assertNotIn('Delete "$INSTDIR\\mako-client.exe"', files.read_text())
        files, _, _ = tool.write_nsis_includes(self.dir, self.dir, ['mako-launcher.exe', 'mako-client-v3.exe'])
        self.assertNotIn('Delete "$INSTDIR\\mako-client-v3.exe"', files.read_text())

    def test_only_one_workflow_attaches_files_to_a_published_release(self):
        workflows = (ROOT / '.github/workflows').glob('*.yml')
        self.assertEqual([path.name for path in workflows if '\n  release:\n' in path.read_text(encoding='utf-8')],
                         ['release-slint.yml'])

    def test_nsis_script_keeps_the_handover_contract(self):
        script = (ROOT / 'crates/mako-launcher-slint/packaging/windows/installer.nsi').read_text()
        for needle in ('InstallDir "$LOCALAPPDATA\\${PRODUCT}"', 'RequestExecutionLevel user',
                       'Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${PRODUCT}',
                       'WriteUninstaller "$INSTDIR\\uninstall.exe"', '"/P"', '"/UPDATE"', '"/R"', '"/ARGS"'):
            self.assertIn(needle, script)
        self.assertRegex(script, re.compile(r'!define PRODUCT "Mako Launcher"'))


if __name__ == '__main__':
    unittest.main()
