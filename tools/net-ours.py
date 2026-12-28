#!/usr/bin/env python3
import json, os, subprocess, sys, time
client, scenes, out = sys.argv[1:4]
os.makedirs(out, exist_ok=True)


def x(*args):
    return subprocess.run(["xdotool", *args], capture_output=True, text=True).stdout.strip()


def shot(name):
    subprocess.run(["import", "-window", "root", "-crop", "854x480+0+0", f"{out}/{name}.png"])


for scene in json.load(open(scenes)):
    name = scene["name"]
    log = open(f"{out}/{name}.log", "w")
    p = subprocess.Popen([client, "--game-version", "1.21.11", "--connect", "127.0.0.1:25599", "--name", "MakoOracle"], stdout=log, stderr=log, env=dict(os.environ, RUST_LOG="info"))
    if name == "conduct_keys":
        window = ""
        for _ in range(300):
            window = x("search", "--name", "Mako Client").split("\n")[0]
            if window:
                break
            time.sleep(0.2)
        x("windowsize", window, "854", "480")
        x("windowmove", window, "0", "0")
        x("mousemove", "20", "240")
        time.sleep(5)
        shot("long")
        for _ in range(5):
            x("click", "5")
        time.sleep(1)
        shot("scrolled")
        x("key", "Escape")
        time.sleep(1)
        shot("after_escape")
        x("mousemove", "760", "150")
        x("mousedown", "1")
        x("mousemove", "760", "400")
        x("mouseup", "1")
        x("mousemove", "20", "240")
        time.sleep(1)
        shot("bottom")
        x("mousemove", "268", "453")
        x("click", "1")
    try:
        p.wait(timeout=60)
    except subprocess.TimeoutExpired:
        p.kill()
    print(name, p.returncode, flush=True)
