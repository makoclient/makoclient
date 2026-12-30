#!/usr/bin/env python3
"""Carver probes: the real 1.21.11 server as a black box, solid stone world, chosen carvers only.

Each probe in carver_probes.json lists up to a few configured carvers. The world is solid stone,
one fixed biome lists only these carvers, and the carver debug states turn each carved block into
a marker block, so the output is the exact set of carved positions per carver.

Output per probe and seed, in OUT: <probe>-<seed>.carved.gz, a JSON header line and then
little-endian int16 x, y, z and uint16 palette index for every block that is not stone.

Usage: carver_probe.py --work DIR --out DIR --probes FILE [--only NAME ...]
"""

import argparse
import gzip
import json
import os
import shutil
import struct
import sys
import zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import oracle

MARKERS = [
    ("gold_block", "lapis_block", "redstone_block", "glass"),
    ("diamond_block", "coal_block", "netherite_block", "tinted_glass"),
    ("emerald_block", "iron_block", "copper_block", "obsidian"),
]


def carver_json(jar, carver, index):
    base = json.loads(jar.read(f"data/minecraft/worldgen/configured_carver/{carver['base']}.json"))
    config = base["config"]
    for key, value in carver.get("set", {}).items():
        if key == "shape":
            config["shape"].update(value)
        else:
            config[key] = value
    if carver.get("debug", True):
        air, water, lava, barrier = MARKERS[index % len(MARKERS)]
        config["debug_settings"] = {
            "debug_mode": True,
            "air_state": {"Name": f"minecraft:{air}"},
            "water_state": {"Name": f"minecraft:{water}"},
            "lava_state": {"Name": f"minecraft:{lava}"},
            "barrier_state": {"Name": f"minecraft:{barrier}"},
        }
    return base


def pack_builder(probe):
    def build(client_jar, stage, world, export=None, preset="normal"):
        pack = os.path.join(world, "datapacks", "stage")
        root = "data/minecraft/worldgen/"
        files = {}
        with zipfile.ZipFile(client_jar) as jar:
            version = json.loads(jar.read("version.json"))
            settings = json.loads(jar.read(root + "noise_settings/overworld.json"))
            settings["aquifers_enabled"] = False
            settings["ore_veins_enabled"] = False
            settings["surface_rule"] = {
                "type": "minecraft:block",
                "result_state": dict(settings["default_block"]),
            }
            settings["noise_router"]["final_density"] = 1.0
            files[root + "noise_settings/overworld.json"] = settings
            world_preset = json.loads(jar.read(root + "world_preset/normal.json"))
            world_preset["dimensions"]["minecraft:overworld"]["generator"]["biome_source"] = {
                "type": "minecraft:fixed",
                "biome": "minecraft:plains",
            }
            files[root + "world_preset/normal.json"] = world_preset
            ids = []
            for i, carver in enumerate(probe["carvers"]):
                files[root + f"configured_carver/probe_{i}.json"] = carver_json(jar, carver, i)
                ids.append(f"minecraft:probe_{i}")
            biome = json.loads(jar.read(root + "biome/plains.json"))
            biome["features"] = []
            biome["carvers"] = ids
            files[root + "biome/plains.json"] = biome
        for name, value in files.items():
            path = os.path.join(pack, name)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w") as f:
                json.dump(value, f)
        major = version["pack_version"]["data_major"]
        minor = version["pack_version"].get("data_minor", 0)
        meta = {
            "pack": {
                "description": "mako carver probe",
                "pack_format": major,
                "min_format": [major, minor],
                "max_format": [major, minor],
            }
        }
        with open(os.path.join(pack, "pack.mcmeta"), "w") as f:
            json.dump(meta, f)

    return build


def dump(world, name, seed, probe, want, out):
    wanted = set(want)
    palette = {}
    body = bytearray()
    for cx, cz, nbt in oracle.region_chunks(os.path.join(world, "region")):
        if (cx, cz) not in wanted:
            continue
        for section in nbt.get("sections", []):
            sy = section["Y"]
            if not oracle.MIN_SECTION <= sy < oracle.MIN_SECTION + oracle.SECTIONS:
                continue
            indices, states = oracle.section_indices(section)
            if states == ["minecraft:stone"]:
                continue
            ids = [None if s == "minecraft:stone" else palette.setdefault(s, len(palette)) for s in states]
            for k, i in enumerate(indices):
                if ids[i] is not None:
                    body += struct.pack(
                        "<hhhH",
                        cx * 16 + (k & 15),
                        sy * 16 + (k >> 8),
                        cz * 16 + ((k >> 4) & 15),
                        ids[i],
                    )
    header = {"probe": name, "seed": seed, "spec": probe, "chunks": want, "palette": list(palette)}
    with gzip.open(os.path.join(out, f"{name}-{seed}.carved.gz"), "wb") as f:
        f.write((json.dumps(header) + "\n").encode())
        f.write(bytes(body))
    print(f"  {name} seed {seed}: {len(body) // 8} blocks, {list(palette)}", flush=True)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--probes", required=True)
    ap.add_argument("--only", nargs="*", default=[])
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    with open(args.probes) as f:
        probes = json.load(f)
    server_jar, client_jar = oracle.fetch_jars("1.21.11", args.work)
    failed = []
    for name, probe in probes.items():
        if args.only and name not in args.only:
            continue
        want = oracle.area(tuple(probe.get("center", [0, 0])), probe.get("radius", 10))
        oracle.build_datapack = pack_builder(probe)
        for seed in probe.get("seeds", ["0"]):
            root = os.path.join(args.work, f"probe-{name}-{seed}")
            try:
                world = oracle.run_world(server_jar, client_jar, seed, name, want, root, None, "normal")
            except SystemExit as error:
                failed.append(f"{name} seed {seed}: {error}")
                with open(os.path.join(root, "server.log")) as f:
                    print("".join(f.readlines()[-40:]), flush=True)
                continue
            dump(world, name, seed, probe, want, args.out)
            shutil.rmtree(root)
    if failed:
        raise SystemExit("\n".join(failed))


if __name__ == "__main__":
    sys.exit(main())
