#!/usr/bin/env python3
"""Package the Slint launcher (plan row 13, docs/plans/2026-12-08-slint-launcher.md).

The crate builds `mako-launcher-slint`; this tool installs it under the name `mako-launcher(.exe)`, which shortcuts,
the delta file list and the 0.1.x updater expect. The version comes from crates/mako-launcher/tauri.conf.json, like
the launcher's own build script.

  windows  portable folder and zip, and the per-user NSIS installer (needs makensis; it also runs on Linux)
  linux    AppImage (needs appimagetool, or APPIMAGETOOL pointing at it)

Without --launcher/--client the tool builds them with cargo (--release); with --client alone only the launcher.
With --release it also signs the installer or AppImage with `cargo tauri signer sign --app-version`, using the key in
TAURI_SIGNING_PRIVATE_KEY (text or file path) and TAURI_SIGNING_PRIVATE_KEY_PASSWORD. Nothing here prints or stores
key material.

A release needs MAKO_UPDATE_ENDPOINT and MAKO_UPDATE_PUBKEY while the launcher is built: without them it could never
update itself again. On Windows both and the key have the defaults of the founder's PC (~/.mako, updates.makoclient.com).
The tool stops when they are missing or wrong, when the finished launcher does not hold them, and when the signature
belongs to another key.

--dev builds the Dev launcher: cargo features mako-client/dev and mako-launcher-slint/dev (offline play, 1.21.11,
updater off) under the product name "Mako Launcher Dev" and the identifier eu.makomc.launcher.dev, with its own install
folder, shortcuts and uninstall entry, so it installs next to the normal app and never touches it. Files are named
MakoClient-Dev-<version>-... A Dev build is never published, so --dev with --release is an error.
"""
import argparse
import base64
import binascii
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parent.parent
CRATE = ROOT / 'crates/mako-launcher-slint'
PACKAGING = CRATE / 'packaging'
SLINT_BIN = 'mako-launcher-slint'
DEFAULT_ENDPOINT = ('https://updates.makoclient.com/{channel}/latest.json'
                    '?target={{target}}&arch={{arch}}&current_version={{current_version}}')
ENDPOINT_FIELDS = ('{{target}}', '{{arch}}', '{{current_version}}', '{{bundle_type}}')
# The update host takes no larger file. The installer has to fit, or no installed launcher can update.
HOST_MAX_BYTES = 25 * 1024 * 1024
# Files of earlier releases that a later one may not have. A stale mako-client-v3.exe would be started instead of the
# new game, and WebView2Loader.dll belonged to the Tauri launcher.
OLD_WINDOWS_FILES = ('WebView2Loader.dll', 'mako-client-v3.exe')
# Runtime libraries of compilers. They are on the PC that builds, but not on every player's.
FOREIGN_DLLS = ('vcruntime', 'msvcp', 'concrt', 'libgcc', 'libstdc++', 'libwinpthread', 'libc++', 'libunwind')
DEV_PRODUCT = 'Mako Launcher Dev'
DEV_IDENTIFIER = 'eu.makomc.launcher.dev'
SIGNING_VARIABLES = ('TAURI_SIGNING_PRIVATE_KEY', 'TAURI_SIGNING_PRIVATE_KEY_PATH', 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD')


def keyless_environment():
    return {name: value for name, value in os.environ.items() if name.upper() not in SIGNING_VARIABLES}


def run(command, env=None, **kwargs):
    """Runs a build step. Only `sign` passes the signing key on: build scripts of dependencies never see it."""
    print('+', ' '.join(str(part) for part in command), file=sys.stderr)
    subprocess.run([str(part) for part in command], check=True, env=env or keyless_environment(), **kwargs)


def version():
    config = json.loads((ROOT / 'crates/mako-launcher/tauri.conf.json').read_text())
    value = config['version']
    if not re.fullmatch(r'\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?', value):
        raise SystemExit(f'Unsupported version: {value}')
    return value


def version_quad(value):
    numbers = [int(part) for part in value.split('-')[0].split('.')]
    return '.'.join(str(number) for number in (numbers + [0, 0, 0, 0])[:4])


def host_arch():
    machine = platform.machine().lower()
    if machine in ('amd64', 'x86_64'):
        return 'x86_64'
    if machine in ('arm64', 'aarch64'):
        return 'aarch64'
    raise SystemExit(f'Unsupported architecture: {machine}')


def rust_host():
    out = subprocess.run(['rustc', '-vV'], cwd=ROOT, check=True, capture_output=True, text=True).stdout
    return next(line.split(' ', 1)[1] for line in out.splitlines() if line.startswith('host: '))


def build_environment(args):
    """MSVC builds link the C runtime in, because Windows does not come with vcruntime140.dll."""
    env = keyless_environment()
    if args.command == 'windows' and (args.target or rust_host()).endswith('-msvc'):
        env['RUSTFLAGS'] = f"{env.get('RUSTFLAGS', '')} -C target-feature=+crt-static".strip()
    return env


def target_dir():
    out = subprocess.run(['cargo', 'metadata', '--no-deps', '--format-version', '1'], cwd=ROOT, check=True,
                         capture_output=True, text=True).stdout
    return Path(json.loads(out)['target_directory'])


def build_binaries(args, suffix):
    if args.launcher and args.client:
        return Path(args.launcher), Path(args.client)
    fast = args.v3 or args.pgo
    command = ['cargo', 'build', '--release', '-p', 'mako-launcher-slint']
    if not fast and not args.client:
        command += ['-p', 'mako-client']
    if args.dev:
        only_launcher = fast or args.client
        features = 'mako-launcher-slint/dev' if only_launcher else 'mako-client/dev,mako-launcher-slint/dev'
        command += ['--features', features]
    if args.target:
        command += ['--target', args.target]
    run(command, env=build_environment(args), cwd=ROOT)
    release = target_dir() / (args.target or '') / 'release'
    client = Path(args.client) if args.client else release / f'mako-client{suffix}'
    if fast:
        client = build_fast_client(args, suffix)
    return release / f'{SLINT_BIN}{suffix}', client


def build_fast_client(args, suffix):
    out = Path(args.out) / 'client-fast'
    shutil.rmtree(out, ignore_errors=True)
    command = [sys.executable, ROOT / 'tools/build-client-fast.py', '--out', out]
    if args.pgo:
        command.append('--pgo')
    if args.v3:
        command.append('--v3')
    if args.dev:
        command += ['--features', 'mako-client/dev']
    run(command, env=build_environment(args), cwd=ROOT)
    if args.v3:
        args.client_v3 = out / f'mako-client-v3{suffix}'
    return out / f'mako-client{suffix}'


def install_file(source, destination, mode=0o755):
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
    destination.chmod(mode)


def require_release_settings(args):
    """Runs before the long build, so that a missing setting cannot end in a release that never updates again."""
    if args.command == 'windows':
        keys = Path.home() / '.mako'
        os.environ.setdefault('MAKO_UPDATE_ENDPOINT', DEFAULT_ENDPOINT)
        if not os.environ.get('MAKO_UPDATE_PUBKEY') and (keys / 'mako-update.key.pub').is_file():
            os.environ['MAKO_UPDATE_PUBKEY'] = (keys / 'mako-update.key.pub').read_text()
        if not has_signing_key() and (keys / 'mako-update.key').is_file():
            os.environ['TAURI_SIGNING_PRIVATE_KEY'] = str(keys / 'mako-update.key')
    for name in ('MAKO_UPDATE_ENDPOINT', 'MAKO_UPDATE_PUBKEY'):
        os.environ[name] = os.environ.get(name, '').strip()
        if not os.environ[name]:
            raise SystemExit(f'{name} is not set. A launcher built without it can never update itself.')
    if not has_signing_key():
        raise SystemExit('Set TAURI_SIGNING_PRIVATE_KEY (key text or file path) to sign a release.')
    if os.environ.get('MAKO_UPDATE_ALLOW_INSECURE'):
        raise SystemExit('MAKO_UPDATE_ALLOW_INSECURE is only for tests. Remove it from the environment.')
    key_id(os.environ['MAKO_UPDATE_PUBKEY'], 'MAKO_UPDATE_PUBKEY')
    release_endpoint(args)


def has_signing_key():
    return any(os.environ.get(name) for name in SIGNING_VARIABLES[:2])


def release_endpoint(args):
    endpoint = os.environ['MAKO_UPDATE_ENDPOINT']
    channel = getattr(args, 'channel', None)
    if channel and '{channel}' not in endpoint:
        raise SystemExit(f'MAKO_UPDATE_ENDPOINT needs {{channel}}, or both channels are the same feed: {endpoint}')
    address = endpoint
    for field in ENDPOINT_FIELDS:
        address = address.replace(field, '')
    if channel:
        address = address.replace('{channel}', channel)
    if not address.startswith('https://') or '{' in address or '}' in address:
        raise SystemExit(f'MAKO_UPDATE_ENDPOINT is not an https address with known fields: {endpoint}')
    return address


def key_id(text, name):
    """The key number in a minisign public key or signature, as Tauri writes them (base64 of the whole file)."""
    try:
        packed = base64.b64decode(base64.b64decode(text).decode().splitlines()[1])
    except (binascii.Error, UnicodeDecodeError, IndexError):
        packed = b''
    if len(packed) < 42 or packed[:1] != b'E':
        raise SystemExit(f'{name} is not a key or signature of `cargo tauri signer`.')
    return packed[2:10]


def check_update_settings(launcher):
    data = launcher.read_bytes()
    for name in ('MAKO_UPDATE_ENDPOINT', 'MAKO_UPDATE_PUBKEY'):
        if os.environ[name].encode() not in data:
            raise SystemExit(f'{launcher} was built without this {name}. Build it again with the variable set.')


def sign(path, app_version=None):
    env = dict(os.environ)
    env.setdefault('TAURI_SIGNING_PRIVATE_KEY_PASSWORD', '')
    command = ['cargo', 'tauri', 'signer', 'sign']
    key = env.get('TAURI_SIGNING_PRIVATE_KEY', '')
    # The signer takes the text in this variable; a file has its own option. Not Path.is_file(), which fails on Linux
    # when the text of a key is longer than a file name may be.
    if os.path.isfile(key):
        del env['TAURI_SIGNING_PRIVATE_KEY']
        command += ['--private-key-path', key]
    if app_version:
        command += ['--app-version', app_version]
    signature = Path(f'{path}.sig')
    signature.unlink(missing_ok=True)
    run(command + [path], env=env)
    if not signature.is_file():
        raise SystemExit(f'Signing did not write {signature}')
    text = signature.read_text().strip()
    if key_id(text, signature.name) != key_id(os.environ['MAKO_UPDATE_PUBKEY'], 'MAKO_UPDATE_PUBKEY'):
        raise SystemExit(f'{signature.name} was made with another key than MAKO_UPDATE_PUBKEY.')
    if app_version and f'\tversion:{app_version}' not in base64.b64decode(text).decode():
        raise SystemExit('The signature does not name the version, so launchers refuse it. '
                         'Update the Tauri CLI: cargo install tauri-cli --version ^2 --locked')


def imported_dlls(data):
    """The DLL names in the import table of a Windows program; nothing when it is not one."""
    try:
        header = struct.unpack_from('<I', data, 0x3c)[0]
        if data[header:header + 4] != b'PE\0\0':
            return []
        sections, optional_size = struct.unpack_from('<H12xH', data, header + 6)
        optional = header + 24
        directories = optional + (112 if struct.unpack_from('<H', data, optional)[0] == 0x20b else 96)
        table = struct.unpack_from('<I', data, directories + 8)[0]

        def offset(address):
            for index in range(sections):
                size, start, raw_size, raw = struct.unpack_from('<4I', data, optional + optional_size + 40 * index + 8)
                if start <= address < start + max(size, raw_size):
                    return raw + address - start
            raise ValueError(address)

        names = []
        entry = offset(table) if table else None
        while entry is not None:
            name = struct.unpack_from('<I', data, entry + 12)[0]
            if not name:
                break
            at = offset(name)
            names.append(data[at:data.index(b'\0', at)].decode('ascii'))
            entry += 20
        return names
    except (struct.error, ValueError):
        return []


def check_dlls(binary):
    """A program that needs a DLL the player does not have never starts, and so never updates again either."""
    system = Path(os.environ['SystemRoot']) / 'System32' if os.environ.get('SystemRoot') else None
    for name in imported_dlls(binary.read_bytes()):
        lower = name.lower()
        if lower.startswith(('api-ms-win-', 'ext-ms-')):
            continue
        if lower.startswith(FOREIGN_DLLS) or (system and not (system / name).is_file()):
            raise SystemExit(f'{binary.name} needs {name}, which is not part of Windows and not in the package.')


def sha256_sums(directory, names, output):
    lines = []
    for name in names:
        digest = hashlib.sha256((directory / name).read_bytes()).hexdigest()
        lines.append(f'{digest}  {name}')
    (directory / output).write_text('\n'.join(lines) + '\n')


def nsis_path(path):
    text = str(path)
    if '$' in text or '"' in text:
        raise SystemExit(f'NSIS cannot take this path: {text}')
    return text


def write_nsis_includes(work, stage, installed):
    files = work / 'files.nsh'
    unfiles = work / 'unfiles.nsh'
    unlock = work / 'unlock.nsh'
    old = [name for name in OLD_WINDOWS_FILES if name not in installed]

    def delete(names):
        return ''.join(f'Delete "$INSTDIR\\{name}"\n' for name in names)

    files.write_text(''.join(f'File "{nsis_path(stage / name)}"\n' for name in installed) + delete(old),
                     encoding='utf-8')
    unfiles.write_text(delete([*installed, *old]), encoding='utf-8')
    unlock.write_text(''.join(f'Push "$INSTDIR\\{name}"\nCall WaitUnlocked\n' for name in [*installed, *old]),
                      encoding='utf-8')
    return files, unfiles, unlock


def build_installer(stage, installed, out_file, ver, dev=False):
    makensis = shutil.which('makensis')
    if not makensis:
        raise SystemExit('makensis is not installed (Windows: choco install nsis; Fedora: dnf install mingw32-nsis).')
    with tempfile.TemporaryDirectory(prefix='mako-nsis-') as work_name:
        work = Path(work_name)
        files, unfiles, unlock = write_nsis_includes(work, stage, installed)
        defines = [f'-DPRODUCT={DEV_PRODUCT}', f'-DIDENTIFIER={DEV_IDENTIFIER}', '-DDEV'] if dev else []
        run([makensis, '-V2', '-INPUTCHARSET', 'UTF8', *defines, f'-DVERSION={ver}', f'-DVERSION_QUAD={version_quad(ver)}',
             f'-DOUT_FILE={nsis_path(out_file)}', f'-DICON={nsis_path(CRATE / "assets/icon.ico")}',
             f'-DFILES_INC={nsis_path(files)}', f'-DUNFILES_INC={nsis_path(unfiles)}',
             f'-DUNLOCK_INC={nsis_path(unlock)}', PACKAGING / 'windows/installer.nsi'])
    if not out_file.is_file():
        raise SystemExit(f'makensis did not write {out_file}')


def package_prefix(args):
    return 'MakoClient-Dev' if args.dev else 'MakoClient'


def dev_desktop_entry(source, destination):
    text = source.read_text(encoding='utf-8')
    if 'Name=Mako Launcher\n' not in text:
        raise SystemExit(f'{source} has no Name=Mako Launcher line.')
    destination.write_text(text.replace('Name=Mako Launcher\n', f'Name={DEV_PRODUCT}\n', 1), encoding='utf-8')
    destination.chmod(0o644)


def package_windows(args):
    ver = version()
    arch = args.arch or ('arm64' if host_arch() == 'aarch64' else 'x64')
    platform_key = 'windows-aarch64' if arch == 'arm64' else 'windows-x86_64'
    name = f'{package_prefix(args)}-{ver}-windows-{arch}'
    launcher, client = build_binaries(args, '.exe')
    out = Path(args.out)
    stage = out / name
    shutil.rmtree(stage, ignore_errors=True)
    stage.mkdir(parents=True)
    # Exactly what the installer installs, and what the delta file list names.
    install_file(launcher, stage / 'mako-launcher.exe')
    install_file(client, stage / 'mako-client.exe')
    installed = ['mako-launcher.exe', 'mako-client.exe']
    if args.client_v3:
        install_file(args.client_v3, stage / 'mako-client-v3.exe')
        installed.append('mako-client-v3.exe')
    for binary in installed:
        if not (stage / binary).read_bytes().startswith(b'MZ'):
            raise SystemExit(f'{binary} is not a Windows executable.')
        check_dlls(stage / binary)
    shutil.copyfile(ROOT / 'THIRD_PARTY_NOTICES.md', stage / 'THIRD_PARTY_NOTICES.md')

    zip_path = out / f'{name}.zip'
    zip_path.unlink(missing_ok=True)
    with zipfile.ZipFile(zip_path, 'w', zipfile.ZIP_DEFLATED) as archive:
        for entry in sorted(stage.iterdir()):
            archive.write(entry, entry.name)
    setup = out / f'{name}-setup.exe'
    setup.unlink(missing_ok=True)
    build_installer(stage, installed, setup, ver, args.dev)
    print(f'Portable zip: {zip_path}\nInstaller: {setup}')

    if not args.release:
        return
    check_update_settings(stage / 'mako-launcher.exe')
    if setup.stat().st_size > HOST_MAX_BYTES:
        raise SystemExit(f'{setup.name} has {setup.stat().st_size} bytes. The update host takes at most '
                         f'{HOST_MAX_BYTES}, so no installed launcher could get this release.')
    release = Path(args.release_dir or ROOT / '.local/release-slint' / args.channel / ver)
    shutil.rmtree(release, ignore_errors=True)
    release.mkdir(parents=True)
    shutil.copyfile(setup, release / setup.name)
    shutil.copyfile(zip_path, release / zip_path.name)
    sign(release / setup.name, ver)
    sha256_sums(release, [setup.name, zip_path.name], 'SHA256SUMS-windows')
    manifest = [sys.executable, ROOT / 'tools/release-manifest.py', '--version', ver,
                '--endpoint', release_endpoint(args),
                '--out', release, '--artifact', release / setup.name,
                '--platform', platform_key, '--platform', f'{platform_key}-nsis']
    if any((stage / binary).stat().st_size > HOST_MAX_BYTES for binary in installed):
        print('A program file is larger than 25 MiB; this release has no delta update. Launchers download the '
              'installer instead.', file=sys.stderr)
    else:
        file_args = ['node', ROOT / 'tools/release-files.mjs', '--version', ver, '--target', platform_key,
                     '--out', release]
        for binary in installed:
            file_args += ['--file', f'{binary}={stage / binary}']
        run(file_args)
        listing = release / f'files-{platform_key}.json'
        sign(listing)
        manifest += ['--files', listing]
    run(manifest)
    print(f'Release folder: {release}\nPublish it: tools\\publish-updates.ps1 -Channel {args.channel} -Version {ver}')


def package_linux(args):
    ver = version()
    arch = host_arch() if not args.arch else args.arch
    if arch not in ('x86_64', 'aarch64'):
        raise SystemExit(f'Unsupported architecture: {arch}')
    name = f'{package_prefix(args)}-{ver}-linux-{arch}'
    launcher, client = build_binaries(args, '')
    tool = args.appimagetool or os.environ.get('APPIMAGETOOL') or shutil.which('appimagetool')
    if not tool:
        raise SystemExit('appimagetool was not found. Set APPIMAGETOOL or pass --appimagetool.')
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='mako-appdir-') as work_name:
        appdir = Path(work_name) / 'AppDir'
        install_file(launcher, appdir / 'usr/bin/mako-launcher')
        install_file(client, appdir / 'usr/bin/mako-client')
        if args.client_v3:
            install_file(args.client_v3, appdir / 'usr/bin/mako-client-v3')
        install_file(PACKAGING / 'linux/AppRun', appdir / 'AppRun')
        desktop = PACKAGING / 'linux/mako-launcher.desktop'
        if args.dev:
            dev_desktop_entry(desktop, appdir / 'mako-launcher.desktop')
        else:
            install_file(desktop, appdir / 'mako-launcher.desktop', 0o644)
        install_file(CRATE / 'assets/icon.png', appdir / 'mako-launcher.png', 0o644)
        (appdir / '.DirIcon').symlink_to('mako-launcher.png')
        notices = appdir / 'usr/share/doc/mako-launcher/THIRD_PARTY_NOTICES.md'
        install_file(ROOT / 'THIRD_PARTY_NOTICES.md', notices, 0o644)
        check_libraries(appdir / 'usr/bin/mako-launcher')
        image = out / f'{name}.AppImage'
        image.unlink(missing_ok=True)
        env = dict(keyless_environment(), ARCH=arch, APPIMAGE_EXTRACT_AND_RUN='1')
        run([tool, '--no-appstream', appdir, image], env=env)
    image.chmod(image.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    print(f'AppImage: {image}')
    if not args.release:
        return
    check_update_settings(launcher)
    release = Path(args.release_dir or ROOT / '.local/release-slint' / ver)
    release.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(image, release / image.name)
    sign(release / image.name, ver)
    sha256_sums(release, [image.name], 'SHA256SUMS-linux')
    print(f'Release folder: {release}')


def check_libraries(binary):
    ldd = shutil.which('ldd')
    if not ldd or platform.system() != 'Linux':
        return
    result = subprocess.run([ldd, str(binary)], capture_output=True, text=True)
    missing = [line.strip() for line in result.stdout.splitlines() if 'not found' in line]
    if missing:
        raise SystemExit('The launcher needs libraries this machine does not have:\n' + '\n'.join(missing))
    print('Shared libraries the AppImage takes from the system:', file=sys.stderr)
    for line in result.stdout.splitlines():
        print(' ', line.split('(')[0].strip(), file=sys.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest='command', required=True)
    for command in ('windows', 'linux'):
        p = sub.add_parser(command)
        p.add_argument('--launcher', help=f'built {SLINT_BIN} binary (default: cargo build --release)')
        p.add_argument('--client', help='built mako-client binary')
        p.add_argument('--client-v3', help='optional x86-64-v3 client, installed as mako-client-v3')
        p.add_argument('--v3', action='store_true', help='also build the x86-64-v3 (AVX2) client (x86-64 only)')
        p.add_argument('--pgo', action='store_true', help='build the client with PGO, see tools/build-client-fast.py')
        p.add_argument('--target', help='cargo target triple for the build, for example x86_64-pc-windows-gnu')
        p.add_argument('--arch', help='x64|arm64 (windows) or x86_64|aarch64 (linux); default is this machine')
        p.add_argument('--out', default=str(ROOT / '.local/launcher-slint'))
        p.add_argument('--release', action='store_true', help='sign and write the release folder')
        p.add_argument('--release-dir', help='release folder (default .local/release-slint/...)')
        p.add_argument('--dev', action='store_true', help='Dev launcher: offline play, own product name and identifier')
        if command == 'windows':
            p.add_argument('--channel', choices=('stable', 'experimental'), default='experimental')
        else:
            p.add_argument('--appimagetool')
    args = parser.parse_args()
    if args.dev and args.release:
        parser.error('--dev cannot be used with --release: Dev builds are never published')
    if args.launcher and not args.client:
        parser.error('--launcher needs --client')
    if (args.v3 or args.pgo) and (args.client or args.target):
        parser.error('--v3 and --pgo build the client for this machine; do not combine them with --client or --target')
    if args.release:
        require_release_settings(args)
    (package_windows if args.command == 'windows' else package_linux)(args)


if __name__ == '__main__':
    main()
