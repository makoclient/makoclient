#!/usr/bin/env python3
import hashlib
import json
import os
import statistics
import struct
import subprocess
import sys
import tempfile
import time
import zipfile
import zlib
from pathlib import Path

IDENTIFIER = "eu.makomc.launcher"
RUNS = 5
SETTLE = 9


def picture(width, height):
    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    row = b"\0" + b"".join(bytes((x % 256, 90, 160)) for x in range(width))
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(row * height))
        + chunk(b"IEND", b"")
    )


def add_theme(config):
    background = picture(1280, 720)
    theme = {
        "theme_version": 1,
        "name": "Measure",
        "launcher": {"background": {"kind": "image", "file": "bg.png"}},
        "assets": {"bg.png": hashlib.sha256(background).hexdigest()},
    }
    (config / "themes").mkdir()
    with zipfile.ZipFile(config / "themes" / "measure.makotheme", "w") as bundle:
        bundle.writestr("theme.json", json.dumps(theme))
        bundle.writestr("assets/bg.png", background)
    (config / "preferences.json").write_text(json.dumps({"launcher_theme": "measure.makotheme"}))


def status(pid):
    values = {}
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        name, _, value = line.partition(":")
        if name in ("RssAnon", "VmRSS", "VmHWM"):
            values[name] = int(value.split()[0]) / 1024
    return values


def wait_for_window(started):
    search = ["xdotool", "search", "--onlyvisible", "--name", "Mako Launcher"]
    while subprocess.run(search, stdout=subprocess.DEVNULL).returncode != 0:
        if time.monotonic() - started > 60:
            sys.exit("no launcher window")
        time.sleep(0.01)


def run(binary, themed):
    with tempfile.TemporaryDirectory() as home:
        home = Path(home)
        env = dict(os.environ, HOME=str(home))
        for name, folder in (
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_CACHE_HOME", "cache"),
            ("XDG_RUNTIME_DIR", "run"),
        ):
            (home / folder).mkdir(mode=0o700)
            env[name] = str(home / folder)
        config = home / "config" / IDENTIFIER
        config.mkdir()
        if themed:
            add_theme(config)
        started = time.monotonic()
        launcher = subprocess.Popen([binary], env=env)
        try:
            wait_for_window(started)
            window = (time.monotonic() - started) * 1000
            time.sleep(SETTLE)
            if launcher.poll() is not None:
                sys.exit(f"the launcher ended with {launcher.returncode}")
            values = dict(status(launcher.pid), window_ms=window)
            log = home / "data" / IDENTIFIER / "logs" / "launcher.log"
            return values, log.read_text() if log.is_file() else ""
        finally:
            launcher.kill()
            launcher.wait()


def main():
    binary = str(Path(sys.argv[1]).resolve())
    for themed in (False, True):
        results = [run(binary, themed) for _ in range(RUNS)]
        print("with a theme" if themed else "default look")
        for name in ("window_ms", "RssAnon", "VmRSS", "VmHWM"):
            values = [values[name] for values, _ in results]
            print(f"  {name}: median {statistics.median(values):.1f}, all {[round(v, 1) for v in values]}")
        for _, log in results:
            print("".join(f"  | {line}\n" for line in log.splitlines()), end="")


if __name__ == "__main__":
    main()
