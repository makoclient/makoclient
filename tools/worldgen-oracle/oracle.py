#!/usr/bin/env python3
"""Golden worlds from the real 1.21.11 server, used as a black box (no game code is read).

For each seed: downloads the server and client jars from Mojang's public version manifest (never
committed), writes a data pack for the stage built from the jar's own worldgen JSON, starts the
server, force-loads a square of chunks, saves, stops, and reads the region files.

Outputs per seed and stage, in OUT:
  <seed>-<stage>.blocks.gz  header line (JSON) + 24 * 4096 palette indices per chunk (CI only)
  <seed>-<stage>.hashes     one 64-bit hash per section (small; may be committed)
  <seed>-<stage>.biomes.gz  header line (JSON) + 24 * 64 biome palette indices per chunk (CI only)

Stage B0 keeps the vanilla multi-noise biome source (every other stage pins one biome) and writes
only the biomes. --reports DIR also runs the server jar's data generator (`--reports`), which
writes reports/biome_parameters/minecraft/overworld.json there; that file is never committed.

Usage: oracle.py --work DIR --out DIR [--seeds 0 1 -1 mako] [--stages S0 P_NOCAVE] [--radius 8]
       [--center CX CZ] [--preset normal|large_biomes|amplified] [--runs JSON] [--reuse] [--key]

--runs takes several areas at once, [{"preset": "normal", "center": "0 0", "radius": 8}], and gives
each its own folder in OUT. --reuse starts no server for a world that is already in OUT. --key only
prints a name for the worlds the other arguments ask for; it changes with the jars and this file.

Formats are from the Minecraft Wiki pages "Region file format", "Chunk format" and "NBT format".
"""

import argparse
import gzip
import hashlib
import io
import json
import os
import queue
import shutil
import struct
import subprocess
import sys
import threading
import time
import urllib.request
import zipfile
import zlib

MANIFEST = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json"
MIN_SECTION = -4
SECTIONS = 24
# S0: terrain shape only. P_*: probes on top of S0 that isolate one part of the density.
STAGES = ("B0", "S0", "P_NOCAVE", "P_NO3D", "P_3D", "P_3DRAW", "P_NONOODLE", "P_NOODLE", "P_CAVE_IN", "P_CAVE_OUT", "P_SC2", "P_3DLOW", "FULL")
# The cave branch is a range_choice on sloped_cheese (overworld/ or overworld_amplified/, ...).
SLOPED_SUFFIX = "/sloped_cheese"
# World preset -> noise settings file it uses.
SETTINGS = {"normal": "overworld", "large_biomes": "large_biomes", "amplified": "amplified"}


def area(center, radius):
    cx0, cz0 = center
    return [
        (cx, cz)
        for cz in range(cz0 - radius, cz0 + radius)
        for cx in range(cx0 - radius, cx0 + radius)
    ]


def strip_caves(node, caves=True, noodles=True):
    """The overworld final density with the cave branch replaced (`caves`) and the noodle term
    replaced by 1.0 (`noodles`). `caves` True puts sloped_cheese in place of the branch;
    "in" / "out" keep only its when_in_range / when_out_of_range side everywhere (P_CAVE_IN,
    P_CAVE_OUT), which separates the two sides from the choice between them."""
    if isinstance(node, dict):
        sloped = node.get("input")
        if (
            caves
            and node.get("type") == "minecraft:range_choice"
            and isinstance(sloped, str)
            and sloped.endswith(SLOPED_SUFFIX)
        ):
            if caves == "in":
                return node["when_in_range"]
            if caves == "out":
                return node["when_out_of_range"]
            if caves == "sc2":
                # Surface where sloped_cheese = 2: checks it far from 0, where the cave side reads it.
                return {"type": "minecraft:add", "argument1": sloped, "argument2": -2.0}
            return sloped
        out = {k: strip_caves(v, caves, noodles) for k, v in node.items()}
        if (
            noodles
            and out.get("type") == "minecraft:min"
            and out.get("argument2") == "minecraft:overworld/caves/noodle"
        ):
            out["argument2"] = 1.0
        return out
    if isinstance(node, list):
        return [strip_caves(v, caves, noodles) for v in node]
    return node


# ---------------------------------------------------------------- download


def fetch(url, path, sha1=None):
    if os.path.exists(path) and sha1 and file_sha1(path) == sha1:
        return path
    tmp = path + ".part"
    with urllib.request.urlopen(url) as r, open(tmp, "wb") as f:
        shutil.copyfileobj(r, f)
    if sha1 and file_sha1(tmp) != sha1:
        raise SystemExit(f"sha1 mismatch for {url}")
    os.replace(tmp, path)
    return path


def file_sha1(path):
    h = hashlib.sha1()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def downloads(version):
    with urllib.request.urlopen(MANIFEST) as r:
        manifest = json.load(r)
    url = next(v["url"] for v in manifest["versions"] if v["id"] == version)
    with urllib.request.urlopen(url) as r:
        return json.load(r)["downloads"]


def fetch_jars(version, work):
    os.makedirs(work, exist_ok=True)
    d = downloads(version)
    server = fetch(d["server"]["url"], os.path.join(work, f"server-{version}.jar"), d["server"]["sha1"])
    client = fetch(d["client"]["url"], os.path.join(work, f"client-{version}.jar"), d["client"]["sha1"])
    return server, client


# ---------------------------------------------------------------- data pack


def build_datapack(client_jar, stage, world, export=None, preset="normal"):
    """Writes world/datapacks/stage/ from the jar's own JSON. Nothing from the jar is kept in git.

    `export`, if given, also gets the noise_settings and density_function overrides (the files
    the terrain-shape comparison needs) as data/minecraft/worldgen/... for the CI artifact."""
    if stage == "FULL":
        return
    pack = os.path.join(world, "datapacks", "stage")
    with zipfile.ZipFile(client_jar) as jar:
        version = json.loads(jar.read("version.json"))
        major = version["pack_version"]["data_major"]
        minor = version["pack_version"].get("data_minor", 0)
        files = {}
        settings_file = f"data/minecraft/worldgen/noise_settings/{SETTINGS[preset]}.json"
        settings = json.loads(jar.read(settings_file))
        settings["aquifers_enabled"] = False
        settings["ore_veins_enabled"] = False
        settings["surface_rule"] = {
            "type": "minecraft:block",
            "result_state": dict(settings["default_block"]),
        }
        df = "data/minecraft/worldgen/density_function/"
        if stage != "S0":
            router = settings["noise_router"]
            router["final_density"] = strip_caves(
                router["final_density"],
                caves={"P_NONOODLE": False, "P_CAVE_IN": "in", "P_CAVE_OUT": "out", "P_SC2": "sc2"}.get(stage, True),
                noodles=stage not in ("P_NOODLE", "P_CAVE_IN", "P_CAVE_OUT", "P_SC2"),
            )
        if stage == "P_3DRAW":
            # The blended noise at every block (no cells), plus a falling line: the surface shows
            # where the noise equals the line.
            settings["noise_router"]["final_density"] = {
                "type": "minecraft:add",
                "argument1": "minecraft:overworld/base_3d_noise",
                "argument2": {
                    "type": "minecraft:y_clamped_gradient",
                    "from_y": -64,
                    "to_y": 320,
                    "from_value": 1.5,
                    "to_value": -1.5,
                },
            }
        if stage == "P_NO3D":
            files[df + "overworld/base_3d_noise.json"] = 0.0
        if stage == "P_3DLOW":
            # As P_3D, but the line falls from 1.5 at y -64 to -1.5 at y 0, so the surface (and the
            # blended noise it checks) lies below y 0, where P_3D never looks.
            folder = "overworld_amplified" if preset == "amplified" else "overworld"
            files[df + f"{folder}/sloped_cheese.json"] = {
                "type": "minecraft:add",
                "argument1": "minecraft:overworld/base_3d_noise",
                "argument2": {
                    "type": "minecraft:y_clamped_gradient",
                    "from_y": -64,
                    "to_y": 0,
                    "from_value": 1.5,
                    "to_value": -1.5,
                },
            }
        if stage == "P_3D":
            folder = "overworld_amplified" if preset == "amplified" else "overworld"
            files[df + f"{folder}/sloped_cheese.json"] = {
                "type": "minecraft:add",
                "argument1": "minecraft:overworld/base_3d_noise",
                "argument2": {
                    "type": "minecraft:y_clamped_gradient",
                    "from_y": -64,
                    "to_y": 320,
                    "from_value": 1.5,
                    "to_value": -1.5,
                },
            }
        files[settings_file] = settings
        # One fixed biome: frozen oceans otherwise get icebergs (packed ice, snow) from a built-in
        # surface step that the surface rule does not control (seen at chunk 12000, -9000 in run
        # 48788881170). Biomes do not feed the noise router, so the shape is unchanged. B0 checks
        # the biomes themselves, so it keeps the vanilla multi-noise source.
        if stage != "B0":
            preset_file = f"data/minecraft/worldgen/world_preset/{preset}.json"
            world_preset = json.loads(jar.read(preset_file))
            overworld = world_preset["dimensions"]["minecraft:overworld"]
            overworld["generator"]["biome_source"] = {
                "type": "minecraft:fixed",
                "biome": "minecraft:plains",
            }
            files[preset_file] = world_preset
        shape_files = dict(files)
        for name in jar.namelist():
            if name.startswith("data/minecraft/worldgen/biome/") and name.endswith(".json"):
                biome = json.loads(jar.read(name))
                biome["carvers"] = []
                biome["features"] = []
                files[name] = biome
    targets = [(pack, files)]
    if export:
        targets.append((export, shape_files))
    for root, chosen in targets:
        for name, value in chosen.items():
            path = os.path.join(root, name)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w") as f:
                json.dump(value, f)
    meta = {
        "pack": {
            "description": f"mako worldgen oracle stage {stage}",
            "pack_format": major,
            "min_format": [major, minor],
            "max_format": [major, minor],
        }
    }
    with open(os.path.join(pack, "pack.mcmeta"), "w") as f:
        json.dump(meta, f)


# ---------------------------------------------------------------- server


class Server:
    def __init__(self, jar, root):
        self.lines = queue.Queue()
        self.log = open(os.path.join(root, "server.log"), "w")
        self.proc = subprocess.Popen(
            ["java", "-Xmx3G", "-jar", jar, "nogui"],
            cwd=root,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            bufsize=1,
        )
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.proc.stdout:
            self.log.write(line)
            self.log.flush()
            self.lines.put(line)

    def send(self, command):
        self.proc.stdin.write(command + "\n")
        self.proc.stdin.flush()

    def wait_for(self, text, timeout):
        end = time.time() + timeout
        while time.time() < end:
            try:
                line = self.lines.get(timeout=1)
            except queue.Empty:
                if self.proc.poll() is not None:
                    raise SystemExit("server exited early, see server.log")
                continue
            if text in line:
                return line
        raise SystemExit(f"timed out waiting for {text!r}")

    def stop(self):
        try:
            self.send("stop")
            self.proc.wait(timeout=120)
        except Exception:
            self.proc.kill()
        self.log.close()


def run_reports(server_jar, dest):
    """Runs the jar's data generator (`net.minecraft.data.Main --reports`, started through the
    bundler) and leaves the reports in dest/reports. Running the jar reads no game code."""
    os.makedirs(dest, exist_ok=True)
    subprocess.run(
        [
            "java",
            "-DbundlerMainClass=net.minecraft.data.Main",
            "-jar",
            os.path.abspath(server_jar),
            "--reports",
            "--output",
            os.path.abspath(dest),
        ],
        cwd=dest,
        check=True,
        stdout=subprocess.DEVNULL,
    )
    path = os.path.join(dest, "reports", "biome_parameters", "minecraft", "overworld.json")
    if not os.path.exists(path):
        raise SystemExit(f"data generator wrote no {path}")


def run_world(server_jar, client_jar, seed, stage, chunks, root, export, preset):
    if os.path.exists(root):
        shutil.rmtree(root)
    world = os.path.join(root, "world")
    os.makedirs(world)
    build_datapack(client_jar, stage, world, export, preset)
    with open(os.path.join(root, "eula.txt"), "w") as f:
        f.write("eula=true\n")
    props = {
        "level-seed": seed,
        "level-name": "world",
        "level-type": f"minecraft:{preset}",
        "generate-structures": "false",
        "online-mode": "false",
        "spawn-protection": "0",
        "view-distance": "2",
        "simulation-distance": "2",
        "server-port": "25599",
        "enable-rcon": "false",
        "sync-chunk-writes": "true",
    }
    with open(os.path.join(root, "server.properties"), "w") as f:
        for k, v in props.items():
            f.write(f"{k}={v}\n")
    server = Server(server_jar, root)
    try:
        server.wait_for("Done (", 900)
        want = set(chunks)
        # forceload takes at most 256 chunks per command: 16 x 16 blocks of chunks.
        tiles = {(cx >> 4, cz >> 4) for cx, cz in want}
        for tx, tz in sorted(tiles):
            xs = [cx for cx, cz in want if cx >> 4 == tx and cz >> 4 == tz]
            zs = [cz for cx, cz in want if cx >> 4 == tx and cz >> 4 == tz]
            server.send(
                f"forceload add {min(xs) * 16} {min(zs) * 16} {max(xs) * 16 + 15} {max(zs) * 16 + 15}"
            )
        end = time.time() + 3600
        while True:
            time.sleep(10)
            server.send("save-all flush")
            server.wait_for("Saved the game", 600)
            done = full_chunks(os.path.join(world, "region"), want)
            print(f"  {seed} {stage}: {len(done)}/{len(want)} chunks full", flush=True)
            if len(done) == len(want):
                break
            if time.time() > end:
                raise SystemExit("chunks never reached full status")
    finally:
        server.stop()
    return world


# ---------------------------------------------------------------- NBT and regions


def read_nbt(data):
    buf = io.BytesIO(data)

    def u(fmt):
        size = struct.calcsize(fmt)
        return struct.unpack(fmt, buf.read(size))[0]

    def string():
        n = u(">H")
        return buf.read(n).decode("utf-8", "replace")

    def payload(tag):
        if tag == 1:
            return u(">b")
        if tag == 2:
            return u(">h")
        if tag == 3:
            return u(">i")
        if tag == 4:
            return u(">q")
        if tag == 5:
            return u(">f")
        if tag == 6:
            return u(">d")
        if tag == 7:
            return buf.read(u(">i"))
        if tag == 8:
            return string()
        if tag == 9:
            inner = u(">b")
            n = u(">i")
            return [payload(inner) for _ in range(n)]
        if tag == 10:
            out = {}
            while True:
                t = u(">b")
                if t == 0:
                    return out
                name = string()
                out[name] = payload(t)
        if tag == 11:
            n = u(">i")
            return list(struct.unpack(f">{n}i", buf.read(4 * n)))
        if tag == 12:
            n = u(">i")
            return list(struct.unpack(f">{n}Q", buf.read(8 * n)))
        raise ValueError(f"bad NBT tag {tag}")

    tag = u(">b")
    if tag != 10:
        raise ValueError("root is not a compound")
    string()
    return payload(10)


def region_chunks(region_dir):
    """Yields (cx, cz, nbt) for every chunk stored in the region folder."""
    if not os.path.isdir(region_dir):
        return
    for name in sorted(os.listdir(region_dir)):
        if not name.endswith(".mca"):
            continue
        _, rx, rz, _ = name.split(".")
        rx, rz = int(rx), int(rz)
        with open(os.path.join(region_dir, name), "rb") as f:
            data = f.read()
        if len(data) < 8192:
            continue
        for i in range(1024):
            loc = struct.unpack(">I", data[i * 4 : i * 4 + 4])[0]
            offset, count = loc >> 8, loc & 0xFF
            if offset == 0 or count == 0:
                continue
            start = offset * 4096
            length, kind = struct.unpack(">IB", data[start : start + 5])
            body = data[start + 5 : start + 4 + length]
            if kind == 2:
                body = zlib.decompress(body)
            elif kind == 1:
                body = gzip.decompress(body)
            elif kind != 3:
                raise SystemExit(f"chunk compression {kind} not supported")
            yield rx * 32 + (i % 32), rz * 32 + (i // 32), read_nbt(body)


def full_chunks(region_dir, want):
    done = set()
    try:
        for cx, cz, nbt in region_chunks(region_dir):
            if (cx, cz) in want and nbt.get("Status") == "minecraft:full":
                done.add((cx, cz))
    except (struct.error, zlib.error, ValueError):
        pass  # a region being written; try again next round
    return done


def state_string(entry):
    name = entry["Name"]
    props = entry.get("Properties") or {}
    if not props:
        return name
    return name + "[" + ",".join(f"{k}={props[k]}" for k in sorted(props)) + "]"


def state_id(state):
    return struct.unpack("<I", hashlib.sha256(state.encode()).digest()[:4])[0]


def section_indices(section):
    """4096 palette indices (y, z, x order) and the palette as state strings."""
    states = section.get("block_states") or {}
    palette = [state_string(e) for e in states.get("palette", [{"Name": "minecraft:air"}])]
    data = states.get("data")
    if not data or len(palette) == 1:
        return [0] * 4096, palette
    bits = max(4, (len(palette) - 1).bit_length())
    per = 64 // bits
    mask = (1 << bits) - 1
    out = []
    for word in data:
        for k in range(per):
            out.append((word >> (k * bits)) & mask)
    return out[:4096], palette


def section_biomes(section):
    """64 biome ids of one section (y, z, x order of quart cells). The palette holds biome ids;
    `data` packs indices with the fewest bits that hold the largest index, and an entry never
    spans two longs (Minecraft Wiki "Chunk format")."""
    biomes = section.get("biomes") or {}
    palette = biomes.get("palette", ["minecraft:plains"])
    data = biomes.get("data")
    if len(palette) == 1 or not data:
        return [palette[0]] * 64
    bits = max(1, (len(palette) - 1).bit_length())
    per = 64 // bits
    if len(data) != (64 + per - 1) // per:
        raise SystemExit(f"biome data has {len(data)} longs for {len(palette)} entries")
    mask = (1 << bits) - 1
    out = []
    for word in data:
        for k in range(per):
            out.append(palette[(word >> (k * bits)) & mask])
    return out[:64]


def dump_biomes(chunks, seed, stage, want, out, name, preset):
    names = {}
    order = []
    body = bytearray()
    for cx, cz in want:
        by_y = {s["Y"]: s for s in chunks[(cx, cz)].get("sections", [])}
        for sy in range(MIN_SECTION, MIN_SECTION + SECTIONS):
            section = by_y.get(sy)
            cells = section_biomes(section) if section is not None else ["minecraft:plains"] * 64
            for b in cells:
                if b not in names:
                    names[b] = len(order)
                    order.append(b)
                body.append(names[b])
    header = {
        "version": "1.21.11",
        "seed": seed,
        "stage": stage,
        "preset": preset,
        "min_section": MIN_SECTION,
        "sections": SECTIONS,
        "chunks": want,
        "palette": order,
    }
    with gzip.open(os.path.join(out, name) + ".biomes.gz", "wb", compresslevel=6) as f:
        f.write((json.dumps(header) + "\n").encode())
        f.write(bytes(body))
    counts = {}
    for b in body:
        counts[order[b]] = counts.get(order[b], 0) + 1
    print(f"  {seed} {stage}: biome cells {json.dumps(counts)}", flush=True)


def section_hash(indices, palette):
    ids = [state_id(s) for s in palette]
    raw = struct.pack("<4096I", *(ids[i] for i in indices))
    return hashlib.sha256(raw).digest()[:8][::-1].hex()


def dump(world, seed, stage, want, out, name, preset):
    chunks = {}
    for cx, cz, nbt in region_chunks(os.path.join(world, "region")):
        if (cx, cz) in set(want):
            chunks[(cx, cz)] = nbt
    missing = [c for c in want if c not in chunks]
    if missing:
        raise SystemExit(f"missing chunks: {missing[:5]}")
    dump_biomes(chunks, seed, stage, want, out, name, preset)
    if stage == "B0":
        return
    palette = {}
    names = []
    body = io.BytesIO()
    hashes = []
    air_hash = section_hash([0] * 4096, ["minecraft:air"])
    for cx, cz in want:
        by_y = {s["Y"]: s for s in chunks[(cx, cz)].get("sections", [])}
        row = [str(cx), str(cz)]
        for sy in range(MIN_SECTION, MIN_SECTION + SECTIONS):
            section = by_y.get(sy)
            if section is None:
                indices, local = [0] * 4096, ["minecraft:air"]
            else:
                indices, local = section_indices(section)
            row.append(air_hash if section is None else section_hash(indices, local))
            remap = []
            for s in local:
                if s not in palette:
                    palette[s] = len(names)
                    names.append(s)
                remap.append(palette[s])
            if len(names) > 255:
                raise SystemExit("more than 255 block states")
            body.write(bytes(remap[i] for i in indices))
        hashes.append(" ".join(row))
    header = {
        "version": "1.21.11",
        "seed": seed,
        "stage": stage,
        "preset": preset,
        "min_section": MIN_SECTION,
        "sections": SECTIONS,
        "chunks": want,
        "palette": names,
    }
    base = os.path.join(out, name)
    with gzip.open(base + ".blocks.gz", "wb", compresslevel=6) as f:
        f.write((json.dumps(header) + "\n").encode())
        f.write(body.getvalue())
    with open(base + ".hashes", "w") as f:
        f.write(f"# 1.21.11 seed {seed} stage {stage}: cx cz, then one hash per section from Y {MIN_SECTION * 16}\n")
        f.write("\n".join(hashes) + "\n")
    counts = {}
    for b in body.getvalue():
        counts[names[b]] = counts.get(names[b], 0) + 1
    print(f"  {seed} {stage}: block counts {json.dumps(counts)}", flush=True)


def parse_runs(text):
    """--runs as (folder, preset, center, radius)."""
    runs = []
    for run in json.loads(text):
        preset = run["preset"]
        cx, cz = (int(v) for v in run["center"].split())
        radius = int(run["radius"])
        if preset not in SETTINGS or radius < 1:
            raise SystemExit(f"bad run {run}")
        runs.append((f"{preset}_{cx}_{cz}_{radius}", preset, (cx, cz), radius))
    if not runs:
        raise SystemExit("--runs is empty")
    return runs


def cache_key(version, seeds, stages, runs):
    jars = downloads(version)
    parts = [jars["server"]["sha1"], jars["client"]["sha1"], file_sha1(__file__), seeds, stages, runs]
    return f"worldgen-{version}-{hashlib.sha256(json.dumps(parts).encode()).hexdigest()}"


def world_files(out, name, stage):
    kinds = ("biomes.gz",) if stage == "B0" else ("biomes.gz", "blocks.gz", "hashes")
    return [os.path.join(out, f"{name}.{kind}") for kind in kinds]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work")
    ap.add_argument("--out")
    ap.add_argument("--version", default="1.21.11")
    ap.add_argument("--seeds", nargs="+", default=["0", "1", "-1", "mako", "7489375462958107353"])
    ap.add_argument("--stages", nargs="+", default=["S0"], choices=STAGES)
    ap.add_argument("--radius", type=int, default=8)
    ap.add_argument("--center", type=int, nargs=2, default=[0, 0], metavar=("CX", "CZ"))
    ap.add_argument("--preset", default="normal", choices=sorted(SETTINGS))
    ap.add_argument("--reports", help="run the data generator and write its reports here")
    ap.add_argument("--runs", help="JSON list of areas, in place of --preset, --center and --radius")
    ap.add_argument("--reuse", action="store_true", help="keep the worlds that OUT already has")
    ap.add_argument("--key", action="store_true", help="print a cache key and stop")
    args = ap.parse_args()
    runs = parse_runs(args.runs) if args.runs else [("", args.preset, tuple(args.center), args.radius)]
    if args.key:
        print(cache_key(args.version, args.seeds, args.stages, runs))
        return
    if not args.work or not args.out:
        ap.error("--work and --out are required")
    server_jar, client_jar = fetch_jars(args.version, args.work)
    if args.reports:
        run_reports(server_jar, args.reports)
    for folder, preset, center, radius in runs:
        out = os.path.join(args.out, folder)
        os.makedirs(out, exist_ok=True)
        chunks = area(center, radius)
        suffix = "" if preset == "normal" else f"-{preset}"
        for stage in args.stages:
            export = os.path.join(out, f"{stage}{suffix}.datapack")
            for seed in args.seeds:
                name = f"{seed}-{stage}{suffix}"
                print(f"seed {seed}, stage {stage}, preset {preset}, center {center}", flush=True)
                root = os.path.join(args.work, f"run-{name}")
                if args.reuse and all(os.path.exists(f) for f in world_files(out, name, stage)):
                    print("  already there", flush=True)
                    build_datapack(client_jar, stage, root, export, preset)
                else:
                    world = run_world(server_jar, client_jar, seed, stage, chunks, root, export, preset)
                    dump(world, seed, stage, chunks, out, name, preset)
                    shutil.copy(os.path.join(root, "server.log"), os.path.join(out, f"{name}.server.log"))
                shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
