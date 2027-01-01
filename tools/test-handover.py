#!/usr/bin/env python3
"""The way of an installed 0.1.35 launcher to the Slint launcher, with throwaway keys and a local update server.

Builds the launcher of tag v0.1.35 and two Slint releases (this version and the next one) exactly as a release is built,
only with a small stand-in for the game. Then it installs the old one, lets it update itself, and lets the new one
update itself again. Runs only in the workflow handover-test.yml: it installs a launcher, trusts a certificate made for
the test and must not reach our real server, which the workflow blocks.

    python tools/test-handover.py --old <checkout of v0.1.35> --out <folder for screenshots and logs>
"""
import argparse
import hashlib
import http.server
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import time
import traceback
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parent.parent
WINDOWS = os.name == 'nt'
CONFIG = ROOT / 'crates/mako-launcher/tauri.conf.json'
OLD_VERSION = '0.1.35'
VERSION = json.loads(CONFIG.read_text(encoding='utf-8'))['version']
NEXT_VERSION = '.'.join([*VERSION.split('.')[:2], str(int(VERSION.split('.')[2]) + 1)])
PORT = 8443
BASE = f'https://localhost:{PORT}'
FIELDS = 'target={{target}}&arch={{arch}}&current_version={{current_version}}'
WINDOW_TITLE = 'Mako Launcher'
# The smallest screen that Windows runs on, as the workflow sets it for Linux.
SCREEN = (1024, 768)
# Everything the old launcher was started with is handed to the new one.
OLD_ARGUMENTS = ['--from-an-old-shortcut', 'with spaces']
KEPT = {'player_name': 'HandoverTest', 'update_channel': 'experimental', 'keep_open': True, 'sound_volume': 35,
        'analytics': False, 'analytics_version': 2, 'daily_count': False, 'crash_reports': False}


def run(command, **kwargs):
    print('+', ' '.join(str(part) for part in command), flush=True)
    return subprocess.run([str(part) for part in command], check=True, **kwargs)


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def wait_for(what, seconds, condition):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = condition()
        if value:
            print(f'ok: {what}', flush=True)
            return value
        time.sleep(0.5)
    raise AssertionError(f'timed out after {seconds} s: {what}')


def check(what, condition):
    if not condition:
        raise AssertionError(what)
    print(f'ok: {what}', flush=True)


def inside(window, free):
    return (window[2] > window[0] and window[3] > window[1]
            and window[0] >= free[0] and window[1] >= free[1] and window[2] <= free[2] and window[3] <= free[3])


class Site:
    """The update host: https, as both launchers demand it, with a certificate the runner trusts for this test."""

    def __init__(self, work):
        self.folder = work / 'site'
        self.folder.mkdir()
        self.requests = []
        site = self

        class Handler(http.server.SimpleHTTPRequestHandler):
            def __init__(self, *args, **kwargs):
                super().__init__(*args, directory=str(site.folder), **kwargs)

            def do_GET(self):
                site.requests.append(self.path)
                print('server:', self.path, flush=True)
                super().do_GET()

            def log_message(self, *args):
                pass

        certificate, key = work / 'cert.pem', work / 'cert.key'
        run(['openssl', 'req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=localhost',
             '-addext', 'subjectAltName=DNS:localhost', '-keyout', key, '-out', certificate], capture_output=True)
        if WINDOWS:
            run(['certutil', '-addstore', '-f', 'Root', certificate], stdout=subprocess.DEVNULL)
        else:
            run(['sudo', 'cp', certificate, '/usr/local/share/ca-certificates/mako-handover-test.crt'])
            run(['sudo', 'update-ca-certificates'], stdout=subprocess.DEVNULL)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(certificate, key)
        self.server = http.server.ThreadingHTTPServer(('127.0.0.1', PORT), Handler)
        self.server.socket = context.wrap_socket(self.server.socket, server_side=True)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def asked_by(self, version, feed):
        """A launcher of this version asked for the feed of the channel it is set to."""
        for request in self.requests:
            address = urlsplit(request)
            if address.path == f'/{feed}' and parse_qs(address.query).get('current_version') == [version]:
                return True
        return False


def platform_name():
    return 'windows-x86_64' if WINDOWS else 'linux-x86_64'


def feed_name():
    return 'experimental/latest.json' if WINDOWS else 'latest-linux-x86_64.json'


def endpoint():
    if WINDOWS:
        return f'{BASE}/{{channel}}/latest.json?{FIELDS}'
    return f'{BASE}/latest-linux-{{{{arch}}}}.json?{FIELDS}'


def make_client(work):
    """Stands in for the game: a real program, and as in the real release too large for the delta update."""
    client = work / ('mako-client.exe' if WINDOWS else 'mako-client')
    program = Path(os.environ['SystemRoot']) / 'System32/where.exe' if WINDOWS else Path('/bin/true')
    client.write_bytes(program.read_bytes() + bytes(26 * 1024 * 1024))
    client.chmod(0o755)
    return client


def build_old(source, client, work):
    version = json.loads((source / 'crates/mako-launcher/tauri.conf.json').read_text(encoding='utf-8'))['version']
    check(f'the old source is {OLD_VERSION}', version == OLD_VERSION)
    override = work / 'tauri.json'
    override.write_text(json.dumps({
        'bundle': {'active': True, 'targets': ['nsis' if WINDOWS else 'appimage'],
                   'resources': {client.as_posix(): client.name}},
        'plugins': {'updater': {'pubkey': os.environ['MAKO_UPDATE_PUBKEY'], 'requireSignedVersion': True}}}))
    kind = 'nsis' if WINDOWS else 'appimage'
    run(['cargo', 'tauri', 'build', '--bundles', kind, '--config', override], cwd=source / 'crates/mako-launcher',
        env={**os.environ, 'NO_STRIP': 'true'})
    bundle = source / 'target/release/bundle' / kind
    return next(bundle.glob('*-setup.exe' if WINDOWS else '*.AppImage'))


def build_new(version, client, site, work):
    text = CONFIG.read_text(encoding='utf-8')
    release = work / f'release-{version}'
    try:
        CONFIG.write_text(text.replace(f'"version": "{VERSION}"', f'"version": "{version}"'), encoding='utf-8')
        command = [sys.executable, ROOT / 'tools/package-launcher-slint.py', 'windows' if WINDOWS else 'linux',
                   '--release', '--release-dir', release, '--client', client]
        run(command, cwd=ROOT)
    finally:
        CONFIG.write_text(text, encoding='utf-8')
    if WINDOWS:
        check(f'{version} has no delta list, like the real release', not list(release.glob('files-*.json')))
        return release
    # The same call as in release-slint.yml.
    image = release / f'MakoClient-{version}-linux-x86_64.AppImage'
    run([sys.executable, ROOT / 'tools/release-manifest.py', '--version', version, '--endpoint', endpoint(),
         '--out', release, '--artifact', image, '--name', feed_name(), '--url', f'{BASE}/{version}/{image.name}',
         '--platform', platform_name(), '--platform', f'{platform_name()}-appimage'])
    return release


def publish(release, version, site):
    folder = site.folder / ('experimental' if WINDOWS else '.')
    shutil.copytree(release, folder / version, dirs_exist_ok=True)
    manifest = folder / 'latest.new'
    shutil.copy(release / Path(feed_name()).name, manifest)
    manifest.replace(folder / Path(feed_name()).name)


def screenshot(out, name):
    target = out / f'{name}.png'
    if WINDOWS:
        script = ('Add-Type -AssemblyName System.Windows.Forms, System.Drawing;'
                  '$b = [Windows.Forms.SystemInformation]::VirtualScreen;'
                  '$i = New-Object Drawing.Bitmap $b.Width, $b.Height;'
                  '[Drawing.Graphics]::FromImage($i).CopyFromScreen($b.Location, [Drawing.Point]::Empty, $b.Size);'
                  f"$i.Save('{target}')")
        subprocess.run(['powershell', '-NoProfile', '-Command', script], check=False)
    else:
        subprocess.run(['import', '-window', 'root', str(target)], check=False)


class Windows:
    folder = Path(os.environ.get('LOCALAPPDATA', '.')) / 'Mako Launcher'
    config = Path(os.environ.get('APPDATA', '.')) / 'eu.makomc.launcher'
    launcher = folder / 'mako-launcher.exe'
    uninstall_key = r'Software\Microsoft\Windows\CurrentVersion\Uninstall\Mako Launcher'

    def install(self, setup):
        run([setup, '/S'])
        wait_for('the old launcher is installed', 60, self.launcher.is_file)
        # What the real 0.1.35 has beside the launcher, and a leftover of an even older release that the new launcher
        # would prefer over the new game.
        for name in ('WebView2Loader.dll', 'mako-client-v3.exe'):
            (self.folder / name).write_bytes(b'MZ old')

    def start(self, arguments, log):
        subprocess.Popen([str(self.launcher), *arguments], stdout=log, stderr=log)

    def running(self):
        out = subprocess.run(['tasklist', '/FI', 'IMAGENAME eq mako-launcher.exe', '/FO', 'CSV', '/NH'],
                             capture_output=True, text=True).stdout
        return out.count('mako-launcher.exe')

    def stop(self):
        subprocess.run(['taskkill', '/F', '/IM', 'mako-launcher.exe'], capture_output=True)
        wait_for('the launcher is closed', 20, lambda: not self.running())

    def shortcut_targets(self):
        folders = [Path(os.environ['APPDATA']) / 'Microsoft/Windows/Start Menu/Programs',
                   Path(os.environ['USERPROFILE']) / 'Desktop']
        targets = []
        for link in (link for folder in folders for link in folder.rglob('Mako*.lnk')):
            script = f"(New-Object -ComObject WScript.Shell).CreateShortcut('{link}').TargetPath"
            targets.append(subprocess.run(['powershell', '-NoProfile', '-Command', script], capture_output=True,
                                          text=True).stdout.strip())
        return targets

    def check_installed(self, version, release):
        import winreg
        stage = next((ROOT / '.local/launcher-slint').glob(f'MakoClient-{version}-windows-x64'))
        for name in ('mako-launcher.exe', 'mako-client.exe'):
            check(f'{name} is the one of {version}', sha256(self.folder / name) == sha256(stage / name))
        names = sorted(path.name for path in self.folder.iterdir())
        check(f'nothing else is left in the folder: {names}',
              names == ['mako-client.exe', 'mako-launcher.exe', 'uninstall.exe'])
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, self.uninstall_key) as key:
            check(f'Installed apps shows {version}', winreg.QueryValueEx(key, 'DisplayVersion')[0] == version)
        targets = self.shortcut_targets()
        check(f'Start menu and desktop open the new launcher: {targets}',
              len(targets) == 2 and all(Path(target) == self.launcher for target in targets))

    def check_process(self):
        pass

    def set_screen(self, width, height):
        """Some runners cannot do every size. Says whether this one has it now."""
        import ctypes
        import ctypes.wintypes as win
        user = ctypes.windll.user32
        # A DEVMODEW: its own size stands at byte 68, what is set at 72, width and height at 172.
        mode = ctypes.create_string_buffer(220)
        mode[68:70] = (220).to_bytes(2, 'little')
        user.EnumDisplaySettingsW(None, win.DWORD(-1), mode)
        mode[72:76] = (0x80000 | 0x100000).to_bytes(4, 'little')
        mode[172:180] = width.to_bytes(4, 'little') + height.to_bytes(4, 'little')
        user.ChangeDisplaySettingsW(mode, 0)
        time.sleep(3)
        return (user.GetSystemMetrics(0), user.GetSystemMetrics(1)) == (width, height)

    def window(self):
        """What the player sees of the launcher's window, the screen without its taskbar (both as left, top, right and
        bottom), and the title of the window in front."""
        import ctypes
        import ctypes.wintypes as win
        user = ctypes.windll.user32
        user.FindWindowW.restype = user.GetForegroundWindow.restype = win.HWND
        window, free = win.RECT(), win.RECT()
        handle = win.HWND(user.FindWindowW(None, WINDOW_TITLE))
        ctypes.windll.dwmapi.DwmGetWindowAttribute(handle, 9, ctypes.byref(window), ctypes.sizeof(window))
        user.SystemParametersInfoW(0x30, 0, ctypes.byref(free), 0)
        title = ctypes.create_unicode_buffer(200)
        user.GetWindowTextW(win.HWND(user.GetForegroundWindow()), title, 200)
        return [(area.left, area.top, area.right, area.bottom) for area in (window, free)] + [title.value]

    def other_window_in_front(self):
        import ctypes
        import ctypes.wintypes as win
        user = ctypes.windll.user32
        user.FindWindowW.restype = win.HWND
        # Windows lets this program choose the window in front right after a key: Alt, down and up.
        user.keybd_event(0x12, 0, 0, 0)
        user.keybd_event(0x12, 0, 2, 0)
        user.SetForegroundWindow(win.HWND(user.FindWindowW('Notepad', None)))
        return self.window()[2] not in ('', WINDOW_TITLE)

    def check_window(self, out):
        window, free, front = self.window()
        check(f'the window {window} lies inside the free screen {free}', inside(window, free))
        check(f'the window in front is the launcher: {front!r}', front == WINDOW_TITLE)
        # The player starts the launcher once more while another program is in front.
        other = subprocess.Popen(['notepad'])
        wait_for('another program is in front', 30, self.other_window_in_front)
        subprocess.run([str(self.launcher)], timeout=30, check=True)
        wait_for('a second start brings the launcher to the front', 10, lambda: self.window()[2] == WINDOW_TITLE)
        screenshot(out, 'after-a-second-start')
        other.kill()

    def uninstall(self):
        run([self.folder / 'uninstall.exe', '/S'])
        wait_for('the uninstaller removed the launcher', 60, lambda: not self.launcher.exists())
        check('no shortcut is left', not self.shortcut_targets())


class Linux:
    folder = Path.home() / '.local/share/mako-client'
    config = Path(os.environ.get('XDG_CONFIG_HOME') or Path.home() / '.config') / 'eu.makomc.launcher'
    launcher = folder / 'MakoClient.AppImage'

    def install(self, image):
        self.folder.mkdir(parents=True, exist_ok=True)
        shutil.copy(image, self.launcher)
        self.launcher.chmod(0o755)

    def start(self, arguments, log):
        subprocess.Popen([str(self.launcher), *arguments], stdout=log, stderr=log)

    def processes(self):
        found = []
        for entry in Path('/proc').iterdir():
            try:
                if entry.name.isdecimal() and (entry / 'comm').read_text().startswith('mako-launcher'):
                    found.append(entry)
            except OSError:
                continue
        return found

    def running(self):
        return len(self.processes())

    def stop(self):
        for entry in self.processes():
            os.kill(int(entry.name), signal.SIGTERM)
        wait_for('the launcher is closed', 20, lambda: not self.running())

    def check_installed(self, version, release):
        image = release / f'MakoClient-{version}-linux-x86_64.AppImage'
        check(f'the AppImage is the one of {version}', sha256(self.launcher) == sha256(image))
        check('it can still be started', os.access(self.launcher, os.X_OK))

    def check_process(self):
        """Nothing of the new launcher may come from the old AppImage, which is gone after its last process ended."""
        entry = self.processes()[0]
        environment = dict(part.split('=', 1) for part in (entry / 'environ').read_text().split('\0') if '=' in part)
        mount = environment.pop('APPDIR')
        for name in ('ARGV0', 'OWD', 'PWD', 'OLDPWD'):
            environment.pop(name, None)
        old = {name: value for name, value in environment.items() if '/.mount_' in value.replace(mount, '')}
        check(f'the environment has no path into the old AppImage: {old}', not old)
        maps = {line.split()[-1] for line in (entry / 'maps').read_text().splitlines() if '/.mount_' in line}
        check(f'nothing is loaded from the old AppImage: {maps}', all(path.startswith(mount) for path in maps))

    def check_window(self, out):
        """The display here has no desktop, so nothing puts a window in front."""
        text = subprocess.run(['xwininfo', '-name', WINDOW_TITLE], capture_output=True, text=True, check=True).stdout
        left, top, width, height = (
            int(re.search(rf'{name}: +(-?\d+)', text)[1])
            for name in ('Absolute upper-left X', 'Absolute upper-left Y', 'Width', 'Height'))
        window = (left, top, left + width, top + height)
        check(f'the window {window} lies inside the screen', inside(window, (0, 0, *SCREEN)))

    def uninstall(self):
        pass


def update(system, site, log, out, old, new, arguments):
    site.requests.clear()
    system.start(arguments, log)
    wait_for(f'{old} asks its channel', 90, lambda: site.asked_by(old, feed_name()))
    screenshot(out, f'{old}-running')
    wait_for(f'{new} started and asks the same channel', 180, lambda: site.asked_by(new, feed_name()))
    time.sleep(10)
    screenshot(out, f'{new}-after-the-update')
    check(f'{new} is still running, once', system.running() == 1)
    system.check_process()
    system.check_window(out)


def same_settings(system):
    now = json.loads((system.config / 'preferences.json').read_text(encoding='utf-8'))
    changed = {name: now.get(name) for name, value in KEPT.items() if now.get(name) != value}
    check(f'the settings of {OLD_VERSION} are kept: {changed}', not changed)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--old', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    if not os.environ.get('GITHUB_ACTIONS'):
        raise SystemExit('Only for the workflow: this installs a launcher and trusts a test certificate.')
    if socket.gethostbyname('api.makoclient.com') != '127.0.0.1':
        raise SystemExit('Our real server can be reached. The workflow has to block it first.')
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    # Not in the temporary folder: on Windows that is another drive, and Tauri finds no resources there.
    (ROOT / '.local').mkdir(exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix='handover-', dir=ROOT / '.local'))
    key = work / 'test.key'
    run(['cargo', 'tauri', 'signer', 'generate', '--ci', '--password', '', '-w', key], stdout=subprocess.DEVNULL)
    # Windows releases are signed with a key file, Linux ones with the text of a secret.
    os.environ.update({'MAKO_UPDATE_ENDPOINT': endpoint(), 'MAKO_UPDATE_PUBKEY': Path(f'{key}.pub').read_text().strip(),
                       'TAURI_SIGNING_PRIVATE_KEY': str(key) if WINDOWS else key.read_text(),
                       'TAURI_SIGNING_PRIVATE_KEY_PASSWORD': ''})
    site = Site(work)
    client = make_client(work)
    old = build_old(args.old.resolve(), client, work)
    releases = {version: build_new(version, client, site, work) for version in (VERSION, NEXT_VERSION)}

    system = Windows() if WINDOWS else Linux()
    system.config.mkdir(parents=True, exist_ok=True)
    (system.config / 'preferences.json').write_text(json.dumps(KEPT))
    with open(out / 'launcher.log', 'ab') as log:
        try:
            system.install(old)
            publish(releases[VERSION], VERSION, site)
            update(system, site, log, out, OLD_VERSION, VERSION, OLD_ARGUMENTS)
            system.check_installed(VERSION, releases[VERSION])
            same_settings(system)

            system.stop()
            if WINDOWS:
                print('the screen has 1280x720 now:', system.set_screen(1280, 720), flush=True)
            publish(releases[NEXT_VERSION], NEXT_VERSION, site)
            update(system, site, log, out, VERSION, NEXT_VERSION, [])
            system.check_installed(NEXT_VERSION, releases[NEXT_VERSION])
            same_settings(system)
            system.stop()
            system.uninstall()
            check('the settings stay after uninstalling', (system.config / 'preferences.json').is_file())
        except BaseException:
            traceback.print_exc()
            screenshot(out, 'failed')
            print('Requests:', *site.requests, sep='\n  ')
            raise SystemExit(1) from None
        finally:
            log.flush()
            print((out / 'launcher.log').read_text(errors='replace')[-4000:])
    print(f'PASS: {OLD_VERSION} -> {VERSION} -> {NEXT_VERSION}')


if __name__ == '__main__':
    main()
