#!/usr/bin/env python3
"""Samples single features from the real 1.21.11 server, used as a black box (no game code).

A data pack adds one superflat dimension per experiment. Its only biome has one placed feature
with `fixed_placement` positions, so every sample starts from the decoration random of its chunk
without any placement draw before it. The blocks that differ from the flat layers are written to
OUT/features.json.gz (CI only, never committed).

Usage: features.py --work DIR --out DIR [--seed N] [--radius CHUNKS]
"""

import argparse
import gzip
import json
import os
import shutil
import sys
import time
import zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import oracle  # noqa: E402

VERSION = "1.21.11"
STEP = 9
ORIGIN_Y = -60
GRASS = [("minecraft:bedrock", 1), ("minecraft:dirt", 2), ("minecraft:grass_block", 1)]
SAND = [("minecraft:bedrock", 1), ("minecraft:sandstone", 2), ("minecraft:sand", 1)]
MUD = [("minecraft:bedrock", 1), ("minecraft:dirt", 2), ("minecraft:mud", 1)]
FEATURE = "data/minecraft/worldgen/configured_feature/"

PLANTS = [
    "patch_grass",
    "patch_grass_jungle",
    "patch_large_fern",
    "patch_tall_grass",
    "patch_sunflower",
    "patch_pumpkin",
    "patch_melon",
    "patch_berry_bush",
    "patch_leaf_litter",
    "patch_brown_mushroom",
    "flower_default",
    "flower_plain",
    "flower_meadow",
    "flower_flower_forest",
    "forest_flowers",
    "wildflowers_birch_forest",
]
SANDY = ["patch_cactus", "patch_dead_bush", "patch_dry_grass"]
FORCED = {
    "forced_beehive": ("oak", [{"type": "minecraft:beehive", "probability": 1.0}]),
    "forced_leave_vine": ("oak", [{"type": "minecraft:leave_vine", "probability": 0.25}]),
    "forced_trunk_vine": ("oak", [{"type": "minecraft:trunk_vine"}]),
    "forced_cocoa": ("jungle_tree_no_vine", [{"type": "minecraft:cocoa", "probability": 1.0}]),
}


PAIRS = ["oak", "spruce", "pine", "jungle_tree_no_vine", "forced_beehive", "forced_cocoa", "forced_trunk_vine"]
SPREAD = [
    {"type": "minecraft:count", "count": 2},
    {
        "type": "minecraft:random_offset",
        "xz_spread": {"type": "minecraft:uniform", "min_inclusive": -6, "max_inclusive": 6},
        "y_spread": 0,
    },
]


def nested(name):
    return {"feature": "minecraft:" + name, "placement": []}


SELECTORS = {
    "chance_of_spruce": {
        "type": "minecraft:random_selector",
        "config": {"features": [{"chance": 0.33333334, "feature": nested("spruce")}], "default": nested("pine")},
    },
    "one_of_three": {
        "type": "minecraft:simple_random_selector",
        "config": {"features": [nested("oak"), nested("birch"), nested("spruce")]},
    },
    "coin": {
        "type": "minecraft:random_boolean_selector",
        "config": {"feature_true": nested("oak"), "feature_false": nested("pine")},
    },
}


def experiments(jar):
    names = set(jar.namelist())
    out = {}
    for path in sorted(names):
        if not path.startswith(FEATURE) or not path.endswith(".json"):
            continue
        config = json.loads(jar.read(path))
        if config["type"] not in ("minecraft:tree", "minecraft:fallen_tree"):
            continue
        name = path[len(FEATURE) : -5]
        if "bees" in name or "leaf_litter" in name:
            continue
        layers = MUD if "mangrove" in name else GRASS
        out[name] = ("minecraft:" + name, None, layers)
    for name in PLANTS + SANDY:
        if FEATURE + name + ".json" in names:
            out[name] = ("minecraft:" + name, None, SAND if name in SANDY else GRASS)
    for name, (base, decorators) in FORCED.items():
        config = json.loads(jar.read(FEATURE + base + ".json"))
        config["config"]["decorators"] = decorators
        out[name] = ("mako:" + name, config, GRASS)
    for name, config in SELECTORS.items():
        out[name] = ("mako:" + name, config, GRASS)
    for name in PAIRS:
        feature, _, layers = out[name]
        out["two_" + name] = (feature, None, layers, SPREAD)
    return out


def positions(radius):
    return [(cx, cz) for cz in range(-radius, radius, 2) for cx in range(-radius, radius, 2)]


def write(path, value):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        json.dump(value, f)


def build_pack(client_jar, pack, radius):
    with zipfile.ZipFile(client_jar) as jar:
        version = json.loads(jar.read("version.json"))["pack_version"]
        plains = json.loads(jar.read("data/minecraft/worldgen/biome/plains.json"))
        table = experiments(jar)
    major, minor = version["data_major"], version.get("data_minor", 0)
    write(
        os.path.join(pack, "pack.mcmeta"),
        {"pack": {"description": "mako feature probe", "pack_format": major, "min_format": [major, minor], "max_format": [major, minor]}},
    )
    base = os.path.join(pack, "data", "mako")
    for name, (feature, config, layers, *extra) in table.items():
        if config is not None:
            write(os.path.join(base, "worldgen", "configured_feature", name + ".json"), config)
        spots = [[cx * 16 + 8, ORIGIN_Y, cz * 16 + 8] for cx, cz in positions(radius)]
        write(
            os.path.join(base, "worldgen", "placed_feature", name + ".json"),
            {"feature": feature, "placement": [{"type": "minecraft:fixed_placement", "positions": spots}, *(extra[0] if extra else [])]},
        )
        biome = dict(plains)
        biome["carvers"] = []
        biome["spawners"] = {}
        biome["features"] = [[] for _ in range(STEP)] + [["mako:" + name]]
        write(os.path.join(base, "worldgen", "biome", name + ".json"), biome)
        write(
            os.path.join(base, "dimension", name + ".json"),
            {
                "type": "minecraft:overworld",
                "generator": {
                    "type": "minecraft:flat",
                    "settings": {
                        "biome": "mako:" + name,
                        "layers": [{"block": b, "height": h} for b, h in layers],
                        "features": True,
                        "lakes": False,
                        "structure_overrides": [],
                    },
                },
            },
        )
    return table


def chunk_blocks(nbt, layers):
    flat = [block for block, height in layers for _ in range(height)]
    out = []
    for section in nbt.get("sections", []):
        sy = section["Y"]
        indices, palette = oracle.section_indices(section)
        for i, p in enumerate(indices):
            y = sy * 16 + (i >> 8)
            state = palette[p]
            k = y + 64
            expected = flat[k] if 0 <= k < len(flat) else "minecraft:air"
            if state.split("[")[0] != expected:
                out.append(((i & 15), y, (i >> 4) & 15, state))
    return out


def sample(world, name, layers, radius):
    region = os.path.join(world, "dimensions", "mako", name, "region")
    chunks = {}
    for cx, cz, nbt in oracle.region_chunks(region):
        if -radius - 1 <= cx <= radius and -radius - 1 <= cz <= radius:
            chunks[(cx, cz)] = chunk_blocks(nbt, layers)
    out = []
    for cx, cz in positions(radius):
        ox, oz = cx * 16 + 8, cz * 16 + 8
        blocks = []
        for dx in (-1, 0, 1):
            for dz in (-1, 0, 1):
                for x, y, z, state in chunks.get((cx + dx, cz + dz), []):
                    rx = (cx + dx) * 16 + x - ox
                    rz = (cz + dz) * 16 + z - oz
                    if -16 <= rx < 16 and -16 <= rz < 16:
                        blocks.append([rx, y - ORIGIN_Y, rz, state])
        out.append({"cx": cx, "cz": cz, "blocks": blocks})
    return out


def run(args):
    server_jar, client_jar = oracle.fetch_jars(VERSION, args.work)
    root = os.path.join(args.work, "run-features")
    if os.path.exists(root):
        shutil.rmtree(root)
    world = os.path.join(root, "world")
    pack = os.path.join(world, "datapacks", "probe")
    table = build_pack(client_jar, pack, args.radius)
    shutil.copytree(pack, os.path.join(args.out, "pack"))
    with open(os.path.join(root, "eula.txt"), "w") as f:
        f.write("eula=true\n")
    props = {
        "level-seed": args.seed,
        "level-name": "world",
        "level-type": "minecraft:flat",
        "generate-structures": "false",
        "online-mode": "false",
        "view-distance": "2",
        "simulation-distance": "2",
        "server-port": "25599",
        "pause-when-empty-seconds": "-1",
        "max-tick-time": "-1",
    }
    with open(os.path.join(root, "server.properties"), "w") as f:
        for k, v in props.items():
            f.write(f"{k}={v}\n")
    result = {"seed": args.seed, "experiments": {}}
    server = oracle.Server(server_jar, root)
    try:
        server.wait_for("Done (", 900)
        server.send("gamerule random_tick_speed 0")
        low, high = -args.radius * 16, args.radius * 16 - 1
        half = 0
        for name, (_, _, layers, *_) in table.items():
            for x0, x1 in ((low, half - 1), (half, high)):
                for z0, z1 in ((low, half - 1), (half, high)):
                    server.send(f"execute in mako:{name} run forceload add {x0} {z0} {x1} {z1}")
            want = {(cx, cz) for cx in range(-args.radius, args.radius) for cz in range(-args.radius, args.radius)}
            region = os.path.join(world, "dimensions", "mako", name, "region")
            end = time.time() + 600
            while True:
                time.sleep(3)
                server.send("save-all flush")
                server.wait_for("Saved the game", 600)
                if len(oracle.full_chunks(region, want)) == len(want):
                    break
                if time.time() > end:
                    print(f"{name}: never reached full status", flush=True)
                    break
            server.send(f"execute in mako:{name} run forceload remove all")
            result["experiments"][name] = {"samples": sample(world, name, layers, args.radius)}
            sizes = [len(s["blocks"]) for s in result["experiments"][name]["samples"]]
            print(f"{name}: {sum(1 for s in sizes if s)}/{len(sizes)} samples with blocks", flush=True)
    finally:
        server.stop()
        shutil.copy(os.path.join(root, "server.log"), os.path.join(args.out, "features.server.log"))
    with gzip.open(os.path.join(args.out, "features.json.gz"), "wt") as f:
        json.dump(result, f, separators=(",", ":"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--seed", default="12345")
    ap.add_argument("--radius", type=int, default=12)
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    run(args)


if __name__ == "__main__":
    sys.exit(main())
