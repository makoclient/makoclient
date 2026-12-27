#!/usr/bin/env python3
import os
import pathlib
import queue
import re
import shutil
import subprocess
import sys
import threading
import time

root = pathlib.Path(sys.argv[1]).resolve()
version = sys.argv[2]
out = root / "play-out" / version
exe = root / "target/release/mako-client"
work = pathlib.Path(os.environ.get("RUNNER_TEMP", "/tmp")) / f"play-{version}"
modern = version != "1.8.9"
NAME = "Tester"


class Server:
    def __init__(self):
        self.dir = work / "server"
        java = os.environ["JAVA21" if modern else "JAVA8"] + "/bin/java"
        self.log = open(out / "server.log", "w")
        self.lines = queue.Queue()
        self.seen = []
        self.process = subprocess.Popen(
            [java, "-Xmx3G", "-jar", "server.jar", "nogui"],
            cwd=self.dir, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
        threading.Thread(target=self.read, daemon=True).start()
        self.wait("Done (", 600)

    def read(self):
        for line in self.process.stdout:
            self.log.write(line)
            self.log.flush()
            self.seen.append(line)

    def wait(self, text, seconds, start=0):
        end = time.time() + seconds
        while time.time() < end:
            if any(text in line for line in self.seen[start:]):
                return True
            if self.process.poll() is not None:
                break
            time.sleep(0.2)
        print(f"server never said {text!r}", flush=True)
        return False

    def __call__(self, command, pause=0.3):
        self.process.stdin.write(command + "\n")
        self.process.stdin.flush()
        time.sleep(pause)

    def stop(self):
        try:
            self("stop")
            self.process.wait(60)
        except Exception:
            self.process.kill()


class Client:
    def __init__(self, label, args, env=None):
        config = work / f"config-{label}"
        config.mkdir(parents=True, exist_ok=True)
        full = dict(os.environ, MAKO_CONFIG_DIR=str(config), RUST_LOG="info", WGPU_BACKEND="vulkan", **(env or {}))
        self.log = open(out / f"client-{label}.log", "w")
        self.process = subprocess.Popen(
            [str(exe), "--game-version", version, "--name", NAME, *args],
            stdout=self.log, stderr=subprocess.STDOUT, env=full,
        )

    def alive(self):
        return self.process.poll() is None

    def stop(self):
        if self.alive():
            self.process.terminate()
            try:
                self.process.wait(15)
            except subprocess.TimeoutExpired:
                self.process.kill()


def shot(name, pause=1.5):
    time.sleep(pause)
    subprocess.run(["import", "-window", "root", "-resize", "960x540", str(out / f"{name}.png")], timeout=60)
    print(f"shot {name}", flush=True)


def xdo(*args):
    subprocess.run(["xdotool", *args], timeout=30)
    time.sleep(0.3)


def focus():
    found = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "."], capture_output=True, text=True).stdout.split()
    if found:
        xdo("windowmove", found[-1], "0", "0")
        xdo("windowsize", found[-1], "1280", "720")
        xdo("windowfocus", found[-1])
    xdo("mousemove", "640", "360")


def key(name):
    xdo("key", "--delay", "120", name)


def hold(name, seconds):
    xdo("keydown", name)
    time.sleep(seconds)
    xdo("keyup", name)


def click(button="1"):
    xdo("mousedown", button)
    time.sleep(0.15)
    xdo("mouseup", button)


def make_server():
    directory = work / "server"
    directory.mkdir(parents=True, exist_ok=True)
    shutil.copy(work.parent / f"server-{version}.jar", directory / "server.jar")
    (directory / "eula.txt").write_text("eula=true\n")
    (directory / "server.properties").write_text(
        "online-mode=false\nserver-port=25565\nlevel-seed=4242\nview-distance=10\nsimulation-distance=8\n"
        "gamemode=" + ("survival" if modern else "0") + "\ndifficulty=" + ("easy" if modern else "1") + "\n"
        "spawn-protection=0\nenforce-secure-profile=false\nallow-flight=true\n"
    )
    return Server()


MOBS_MODERN = ["cow", "pig", "sheep", "chicken", "villager", "zombie", "skeleton", "creeper", "spider", "wolf", "horse",
               "enderman", "iron_golem", "armor_stand", "fox", "bee", "camel", "slime"]
MOBS_OLD = ["Cow", "Pig", "Sheep", "Chicken", "Villager", "Zombie", "Skeleton", "Creeper", "Spider", "Wolf",
            "EntityHorse", "Enderman", "VillagerGolem", "ArmorStand", "Slime"]


def at_player(command):
    return f"execute at {NAME} run {command}" if modern else f"execute {NAME} ~ ~ ~ {command}"


def tour(server):
    client = Client("tour", ["--connect", "localhost:25565"])
    time.sleep(3)
    focus()
    shot("01-join-3s", 0)
    server.wait("joined the game", 120)
    time.sleep(1)
    focus()
    shot("02-joined-2s", 1)
    shot("03-joined-12s", 10)
    shot("04-joined-30s", 18)
    server(f"op {NAME}")
    server("time set 6000")
    server("weather clear")
    server("gamerule doDaylightCycle false" if not modern else "gamerule advance_time false")
    server("gamerule doMobSpawning false" if not modern else "gamerule spawn_mobs false")
    server(at_player("tp @p ~ ~ ~ 0 10"))
    for index, yaw in enumerate((0, 90, 180, 270)):
        server(at_player(f"tp @p ~ ~ ~ {yaw} 10"))
        shot(f"05-world-{index}")
    server(at_player("tp @p ~ ~ ~ 0 45"))
    shot("06-ground")
    server(at_player("tp @p ~ ~ ~ 0 -30"))
    shot("07-sky")
    for item in ["diamond_sword", "stone 64", "bow", "torch 64", "golden_apple 8", "fishing_rod", "arrow 64", "water_bucket", "oak_log 64"]:
        server(f"give {NAME} {'minecraft:' if not modern else ''}{item}")
    server(at_player("tp @p ~ ~ ~ 0 5"))
    for slot in "123456":
        key(slot)
        shot(f"10-hand-{slot}")
    key("1")
    xdo("mousedown", "1")
    shot("11-swing", 0.1)
    xdo("mouseup", "1")
    key("3")
    xdo("mousedown", "3")
    shot("12-bow-drawn", 1.5)
    xdo("mouseup", "3")
    key("1")
    server(at_player("tp @p ~ ~ ~ 0 10"))
    server(at_player("fill ~-12 ~-1 ~1 ~12 ~-1 ~16 " + ("grass_block" if modern else "grass")))
    server(at_player("fill ~-12 ~ ~1 ~12 ~6 ~16 air"))
    names = MOBS_MODERN if modern else MOBS_OLD
    for index, mob in enumerate(names):
        x, z = (index % 6) * 2 - 5, 4 + (index // 6) * 3
        server(at_player(f"summon {mob} ~{x} ~ ~{z} " + ("{NoAI:1b,Rotation:[180f,0f]}" if modern else "{NoAI:1,Rotation:[180f,0f]}")), 0.2)
    shot("20-mobs", 4)
    server(at_player("tp @p ~ ~ ~3 0 20"))
    shot("21-mobs-near", 3)
    key("F5")
    shot("22-third-back")
    key("F5")
    shot("23-third-front")
    key("F5")
    server("kill @e[type=!minecraft:player]" if modern else "kill @e[type=!Player]")
    server(at_player("tp @p ~ ~ ~ 0 10"))
    key("e")
    shot("30-inventory")
    key("Escape")
    server(at_player("setblock ~ ~ ~2 chest"))
    server(at_player("tp @p ~ ~ ~ 0 35"))
    time.sleep(1)
    click("3")
    shot("31-chest")
    key("Escape")
    server(at_player("setblock ~ ~ ~2 " + ("crafting_table" if modern else "crafting_table")))
    time.sleep(1)
    click("3")
    shot("32-crafting")
    key("Escape")
    server(at_player("tp @p ~ ~ ~ 0 0"))
    server(f"say Hello {NAME}, this is a chat line")
    server(f"title {NAME} actionbar " + '{"text":"action bar text"}')
    server("scoreboard objectives add side dummy" + (' "Side Bar"' if modern else " SideBar"))
    server("scoreboard objectives setdisplay sidebar side")
    server(f"scoreboard players set {NAME} side 5")
    if modern:
        server('bossbar add test:one "Boss bar"')
        server("bossbar set test:one players @a")
        server(f"effect give {NAME} speed 120 1")
    else:
        server(f"effect {NAME} speed 120 1")
    shot("40-hud")
    key("t")
    xdo("type", "--delay", "60", "hello from the player")
    shot("41-chat-open")
    key("Return")
    shot("42-chat-sent")
    key("slash")
    xdo("type", "--delay", "60", "gam")
    key("Tab")
    shot("43-command")
    key("Escape")
    xdo("keydown", "Tab")
    shot("44-tab-list", 1)
    xdo("keyup", "Tab")
    key("F3")
    shot("45-f3")
    key("F3")
    server("scoreboard objectives remove side")
    start = len(server.seen)
    server(at_player("fill ~-4 ~-1 ~-2 ~4 ~-1 ~60 stone"))
    server(at_player("fill ~-4 ~ ~-2 ~4 ~3 ~60 air"))
    server(f"tp {NAME} ~ ~ ~ 0 10" if not modern else at_player("tp @p ~ ~ ~ 0 10"))
    time.sleep(2)
    hold("w", 3)
    xdo("keydown", "Control_L")
    xdo("keydown", "w")
    xdo("keydown", "space")
    time.sleep(3)
    for name in ("space", "w", "Control_L"):
        xdo("keyup", name)
    server(f"data get entity {NAME} Pos" if modern else at_player("testfor @p"))
    shot("50-after-walk")
    moved = [line for line in server.seen[start:] if re.search(r"moved (too quickly|wrongly)|Pos|entity data", line)]
    (out / "movement.txt").write_text("".join(moved))
    key("Escape")
    shot("60-pause")
    xdo("mousemove", "640", "360")
    key("Escape")
    time.sleep(1)
    server(f"gamemode {'creative' if modern else '1'} {NAME}")
    server(f"tp {NAME} 3000 120 3000 0 30")
    shot("70-far-1s", 1)
    shot("71-far-4s", 3)
    shot("72-far-12s", 8)
    shot("73-far-30s", 18)
    server(f"gamemode {'survival' if modern else '0'} {NAME}")
    server(at_player("setblock ~ ~-1 ~ stone"))
    server(at_player("fill ~-6 ~-1 ~1 ~6 ~-1 ~10 " + ("water" if modern else "water")))
    shot("74-water", 3)
    server("time set 18000")
    shot("75-night", 3)
    server("time set 6000")
    if modern:
        server(f"execute in minecraft:the_nether run tp {NAME} 0 80 0 0 10", 1)
        shot("80-nether-3s", 3)
        shot("81-nether-20s", 17)
        server(f"execute in minecraft:overworld run tp {NAME} 0 120 0 0 30", 1)
        shot("82-back", 8)
    server(f"kill {NAME}")
    shot("90-death", 4)
    (out / "alive.txt").write_text(f"client running at the end: {client.alive()}\nexit: {client.process.poll()}\n")
    client.stop()


def frames(server, label, teleports):
    env = {
        "MAKO_FRAME_STATS": "1", "MAKO_FRAME_STATS_SCENE": "turn", "MAKO_FRAME_STATS_WARMUP": "40",
        "MAKO_FRAME_STATS_SECONDS": "40", "MAKO_FRAME_STATS_WINDOW": "1280x720",
    }
    start = len(server.seen)
    client = Client(label, ["--connect", "localhost:25565"], env)
    server.wait("joined the game", 120, start)
    server("time set 6000")
    server(f"gamemode {'creative' if modern else '1'} {NAME}")
    server(f"tp {NAME} 8 110 8 0 15")
    if teleports:
        time.sleep(40)
        for step in range(1, 6):
            server(f"tp {NAME} {8 + step * 400} 110 8 0 15", 7)
    try:
        client.process.wait(240)
    except subprocess.TimeoutExpired:
        print(f"{label}: no summary", flush=True)
        client.stop()
    time.sleep(3)


def press(x, y):
    xdo("mousemove", str(x), str(y))
    click()


def menus():
    client = Client("menu", [])
    time.sleep(12)
    focus()
    shot("m1-title", 1)
    press(640, 461)
    shot("m2-after-ok", 3)
    press(636, 304)
    shot("m3-singleplayer", 5)
    press(876, 594)
    shot("m4-next", 5)
    press(400, 666)
    shot("m5-world-5s", 5)
    shot("m6-world-20s", 15)
    shot("m7-world-45s", 25)
    hold("w", 2)
    hold("space", 0.3)
    shot("m8-walked")
    key("e")
    shot("m9-inventory")
    key("e")
    key("Escape")
    shot("m10-pause")
    (out / "menu-alive.txt").write_text(f"client running: {client.alive()}\nexit: {client.process.poll()}\n")
    client.stop()


def chat(server):
    client = Client("chat", ["--connect", "localhost:25565"])
    start = len(server.seen)
    server.wait("joined the game", 120, start)
    time.sleep(3)
    focus()
    click()
    server(f"op {NAME}")
    server(f"tp {NAME} 8 120 8 0 10")
    server('tellraw @a {text:"A",color:"gold",extra:[" plain ",{text:"styled",color:"aqua"}," end"]}')
    server('tellraw @a {translate:"chat.type.announcement",with:["Plain",{text:"Styled",color:"green"}]}')
    server(f'give {NAME} minecraft:compass[custom_name=[{{text:"Server ",color:"gold",italic:false}},"Selector"],lore=[["line ",{{text:"one",color:"red"}}]]]')
    server(f'title {NAME} title ["Big ",{{text:"Title",color:"red"}}]')
    shot("c1-chat", 1)
    key("e")
    xdo("mousemove", "424", "556")
    shot("c2-tooltip", 2)
    key("e")
    key("F3")
    shot("c3-f3", 1)
    key("F3")
    server(f"kick {NAME} Please rejoin in a minute")
    shot("c4-kicked", 3)
    client.stop()


def direct(server):
    client = Client("direct", [])
    time.sleep(12)
    focus()
    press(640, 461)
    time.sleep(2)
    press(636, 376)
    time.sleep(3)
    press(636, 592)
    shot("d1-direct", 3)
    start = len(server.seen)
    xdo("type", "--delay", "60", "localhost:25565")
    key("Return")
    shot("d2-joining", 0.5)
    server.wait("joined the game", 90, start)
    shot("d3-joined-10s", 10)
    server(f"gamemode survival {NAME}")
    server(f"data get entity {NAME} Pos")
    hold("w", 1.5)
    server(f"data get entity {NAME} Pos")
    xdo("mousemove_relative", "--sync", "300", "0")
    shot("d4-walked-turned", 1)
    key("e")
    shot("d5-inventory", 1.5)
    key("e")
    shot("d6-closed", 1)
    key("Escape")
    shot("d7-pause", 1)
    (out / "direct-movement.txt").write_text("".join(l for l in server.seen[start:] if re.search(r"entity data|lost connection|moved", l)))
    client.stop()


def play(server):
    client = Client("play", ["--connect", "localhost:25565"])
    start = len(server.seen)
    server.wait("joined the game", 120, start)
    time.sleep(3)
    focus()
    click()
    server(f"gamemode survival {NAME}")
    server(f"clear {NAME}")
    server(f"give {NAME} minecraft:oak_planks 64")
    server(f"give {NAME} minecraft:iron_pickaxe")
    server("time set 6000")
    server("gamerule spawn_mobs false")
    server("kill @e[type=!minecraft:player]")
    server(f"tp {NAME} 8 140 8 0 0")
    server(at_player("fill ~-8 ~-1 ~-8 ~8 ~-1 ~30 stone"), 1)
    server(at_player("fill ~-8 ~ ~-8 ~8 ~4 ~30 air"), 1)
    server(f"tp {NAME} 8 140 8 0 45")
    time.sleep(3)
    key("1")
    click("3")
    shot("p01-placed", 1)
    key("2")
    xdo("mousedown", "1")
    shot("p02-digging", 0.3)
    time.sleep(2)
    xdo("mouseup", "1")
    shot("p03-dug", 1)
    server(f"tp {NAME} 8 140 8 0 10")
    server(at_player("summon zombie ~ ~ ~2.5 {NoAI:1b}"), 1)
    shot("p04-zombie", 1)
    click("1")
    shot("p05-hit", 0.05)
    for _ in range(12):
        click("1")
        time.sleep(0.5)
    shot("p06-killed", 0.2)
    server(at_player("summon zombie ~ ~ ~5"), 1)
    server("difficulty normal")
    shot("p07-attacked", 4)
    server("kill @e[type=zombie]")
    server("difficulty peaceful")
    server(f"tp {NAME} 8 140 8 0 0")
    server(f"data get entity {NAME} Pos")
    hold("w", 2)
    server(f"data get entity {NAME} Pos")
    key("w")
    xdo("keydown", "w")
    time.sleep(1.5)
    xdo("keyup", "w")
    for name in ("Control_L", "w", "space"):
        xdo("keydown", name)
    time.sleep(2)
    for name in ("space", "w", "Control_L"):
        xdo("keyup", name)
    server(f"data get entity {NAME} Pos")
    server(f"damage {NAME} 40")
    shot("p08-death", 3)
    press(640, 425)
    shot("p09-respawned", 4)
    shot("p10-respawned-15s", 11)
    server(f"gamemode creative {NAME}")
    key("e")
    shot("p11-creative", 2)
    key("Escape")
    server(f"execute in minecraft:the_nether run tp {NAME} 0 80 0 0 10", 1)
    shot("p12-nether", 12)
    server(f"execute in minecraft:the_end run tp {NAME} 0 80 0 0 30", 1)
    shot("p13-end", 12)
    server(f"execute in minecraft:overworld run tp {NAME} 0 120 0 0 30", 1)
    shot("p14-back", 12)
    text = "".join(line for line in server.seen[start:] if re.search(r"moved (too quickly|wrongly)|entity data|lost connection", line))
    (out / "play-movement.txt").write_text(text)
    (out / "play-alive.txt").write_text(f"client running: {client.alive()}\nexit: {client.process.poll()}\n")
    client.stop()


def main():
    out.mkdir(parents=True, exist_ok=True)
    stage = os.environ.get("STAGE", "chat").split()
    server = make_server()
    try:
        if "tour" in stage:
            tour(server)
        chat(server)
        if "frames" in stage:
            frames(server, "frames-turn", False)
            frames(server, "frames-loading", True)
    finally:
        server.stop()
    for log in sorted(out.glob("client-frames-*.log")):
        for line in log.read_text(errors="replace").splitlines():
            if line.startswith(("summary", "worst frame", "shown frames")):
                print(f"{version} {log.stem}: {line}")


if __name__ == "__main__":
    main()
