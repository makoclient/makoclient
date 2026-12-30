#!/usr/bin/env python3
"""Golden worlds for the decoration engine: runs oracle.py's server loop with feature data packs.

Stages:
  PF  solid stone up to Y 199, one biome, one marker block per placement modifier question
  OR  the same stone, ore and disk features at fixed heights on every chunk corner
  OS  vanilla shape, one biome, ores that replace any block near the surface
  LK  the same stone, lakes at fixed heights
  HM  the same stone, blobs of leaves, water and stone above it, then one marker per heightmap
  SP  vanilla shape, one biome, many springs of three settings
  IX  the same stone, vanilla biomes packed 16 times denser, every placed feature of a biome list
      replaced by one marker block of its own (IX.datapack/markers.json), so its seed can be read
  RF  vanilla shape (no surface rule, aquifers, veins, carvers) and vanilla biomes with vanilla
      feature lists; every feature type outside SUPPORTED becomes no_op, so order stays vanilla

Usage: decoration.py --work DIR --out DIR [--stages PF OR OS LK HM SP IX RF] [--seeds 0 mako] [--radius 8]
       [--center CX CZ] [--reports DIR]
"""

import argparse
import json
import os
import shutil
import sys
import zipfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import oracle  # noqa: E402

STAGES = ("PF", "OR", "OS", "LK", "HM", "SP", "IX", "RF")
SUPPORTED = {"ore", "scattered_ore", "disk", "spring_feature", "lake"}
COLORS = (
    "white orange magenta light_blue yellow lime pink gray light_gray cyan purple blue brown green red black"
).split()
MARKERS = [f"minecraft:{c}_{k}" for k in ("wool", "concrete", "terracotta", "stained_glass") for c in COLORS]
WOODS = "oak spruce birch jungle acacia dark_oak mangrove cherry pale_oak".split()
W = "data/minecraft/worldgen/"


def state(name, **props):
    out = {"Name": name}
    if props:
        out["Properties"] = props
    return out


def simple(name, **props):
    return {"type": "minecraft:simple_state_provider", "state": state(name, **props)}


def at(y):
    return {"absolute": y}


def uniform(lo, hi):
    return {"type": "minecraft:uniform", "min_inclusive": lo, "max_inclusive": hi}


def height(kind, lo, hi, **extra):
    return {
        "type": "minecraft:height_range",
        "height": {"type": f"minecraft:{kind}", "min_inclusive": at(lo), "max_inclusive": at(hi), **extra},
    }


def mod(kind, **fields):
    return {"type": f"minecraft:{kind}", **fields}


SQUARE = mod("in_square")


def offset(xz, y):
    return mod("random_offset", xz_spread=xz, y_spread=y)


def marker_feature(i):
    return {"type": "minecraft:simple_block", "config": {"to_place": simple(MARKERS[i])}}


def placement_probes():
    fixed = height("uniform", 100, 100)
    spread = height("uniform", -60, 190)
    probes = [
        [SQUARE, spread],
        [mod("count", count=4), SQUARE, spread],
        [mod("count", count=3), SQUARE, mod("count", count=2), spread],
        [fixed, SQUARE, spread],
        [SQUARE, height("trapezoid", 0, 150)],
        [SQUARE, height("trapezoid", 0, 151)],
        [SQUARE, height("trapezoid", 0, 150, plateau=50)],
        [SQUARE, height("biased_to_bottom", 0, 150)],
        [SQUARE, height("biased_to_bottom", 0, 150, inner=10)],
        [SQUARE, height("very_biased_to_bottom", 0, 150)],
        [SQUARE, height("very_biased_to_bottom", 0, 150, inner=8)],
        [fixed, offset(uniform(-7, 7), uniform(-16, 16))],
        [SQUARE, spread, offset(0, -1), SQUARE],
        [fixed, offset(0, {"type": "minecraft:biased_to_bottom", "min_inclusive": -16, "max_inclusive": 16}), SQUARE],
        [
            fixed,
            offset(
                0,
                {
                    "type": "minecraft:clamped_normal",
                    "mean": 0.0,
                    "deviation": 5.0,
                    "min_inclusive": -16,
                    "max_inclusive": 16,
                },
            ),
            SQUARE,
        ],
        [
            fixed,
            offset(0, {"type": "minecraft:clamped", "source": uniform(-16, 16), "min_inclusive": -5, "max_inclusive": 9}),
            SQUARE,
        ],
        [
            fixed,
            offset(
                0,
                {
                    "type": "minecraft:weighted_list",
                    "distribution": [
                        {"data": -3, "weight": 5},
                        {"data": uniform(1, 9), "weight": 3},
                        {"data": 12, "weight": 2},
                    ],
                },
            ),
            SQUARE,
        ],
        [mod("rarity_filter", chance=3), SQUARE, spread],
        [mod("count", count=uniform(0, 3)), SQUARE, spread],
        [mod("biome"), SQUARE, spread],
        [mod("count", count=5), mod("rarity_filter", chance=2), SQUARE, spread],
        [mod("count", count=24), SQUARE, mod("noise_threshold_count", noise_level=0.0, below_noise=0, above_noise=1), fixed],
        [mod("noise_based_count", noise_to_count_ratio=100, noise_factor=200.0, noise_offset=0.0), SQUARE, spread],
        [mod("noise_based_count", noise_to_count_ratio=60, noise_factor=16.0, noise_offset=0.3), SQUARE, spread],
        [SQUARE, mod("heightmap", heightmap="WORLD_SURFACE_WG")],
        [SQUARE, mod("heightmap", heightmap="MOTION_BLOCKING"), SQUARE],
        [
            SQUARE,
            height("uniform", 200, 240),
            mod(
                "environment_scan",
                direction_of_search="down",
                max_steps=20,
                target_condition=mod("not", predicate=mod("matching_blocks", blocks="minecraft:air")),
            ),
        ],
        [
            SQUARE,
            spread,
            mod("surface_relative_threshold_filter", heightmap="WORLD_SURFACE_WG", min_inclusive=-80, max_inclusive=-20),
        ],
        [fixed, offset(uniform(3, 3), uniform(2, 2)), SQUARE],
        [mod("count", count=uniform(2, 2)), SQUARE, spread],
    ]
    return [(marker_feature(i), p) for i, p in enumerate(probes)]


def ore(kind, size, block, target="minecraft:stone", discard=0.0):
    rule = (
        {"predicate_type": "minecraft:always_true"}
        if target is None
        else {"predicate_type": "minecraft:block_match", "block": target}
    )
    return {
        "type": f"minecraft:{kind}",
        "config": {
            "size": size,
            "discard_chance_on_air_exposure": discard,
            "targets": [{"target": rule, "state": state(block)}],
        },
    }


def disk(block, radius, half):
    return {
        "type": "minecraft:disk",
        "config": {
            "half_height": half,
            "radius": radius,
            "state_provider": {"fallback": simple(block), "rules": []},
            "target": mod("matching_blocks", blocks="minecraft:stone"),
        },
    }


def ore_probes():
    out = []
    y = -52
    for i, size in enumerate((3, 4, 7, 8, 9, 12, 17, 20)):
        out.append((ore("ore", size, MARKERS[i]), [height("uniform", y, y)]))
        y += 14
    out.append((ore("ore", 33, MARKERS[8]), [mod("rarity_filter", chance=4), height("uniform", 66, 66)]))
    out.append((ore("ore", 64, MARKERS[9]), [mod("rarity_filter", chance=6), height("uniform", 92, 92)]))
    out.append((ore("scattered_ore", 3, MARKERS[10]), [height("uniform", 116, 116)]))
    out.append((ore("scattered_ore", 9, MARKERS[11]), [height("uniform", 130, 130)]))
    out.append((disk(MARKERS[12], uniform(2, 6), 2), [height("uniform", 145, 145)]))
    out.append((disk(MARKERS[13], uniform(0, 8), 1), [mod("rarity_filter", chance=3), height("uniform", 155, 155)]))
    side = [offset(8, 0)]
    out.append((ore("ore", 17, MARKERS[14]), [height("uniform", 196, 203)]))
    out.append((ore("ore", 17, MARKERS[15], discard=0.5), [height("uniform", 196, 200)] + side))
    out.append((ore("ore", 17, MARKERS[16], target=None), [height("uniform", 199, 215), offset(uniform(8, 8), 0)]))
    out.append((ore("ore", 9, MARKERS[17], target="minecraft:air"), [height("uniform", 199, 230), offset(-8, 0)]))
    out.append((ore("scattered_ore", 6, MARKERS[18], discard=1.0), [height("uniform", 196, 200), offset(4, 0)]))
    out.append((ore("scattered_ore", 6, MARKERS[19], discard=0.5), [height("uniform", 196, 200), offset(12, 0)]))
    return out


def surface_ore_probes():
    return [
        (ore("ore", size, MARKERS[i], target=None), [mod("count", count=2), SQUARE, height("uniform", 40, 110)])
        for i, size in enumerate((3, 9, 17, 25, 33, 64))
    ]


def lake_probes():
    out = []
    for i, y in enumerate((-40, -10, 20, 50, 80, 110, 140)):
        lake = {
            "type": "minecraft:lake",
            "config": {"fluid": simple("minecraft:lava", level="0"), "barrier": simple(MARKERS[i])},
        }
        out.append((lake, [mod("rarity_filter", chance=9), height("uniform", y, y)]))
    lake = {
        "type": "minecraft:lake",
        "config": {"fluid": simple("minecraft:lava", level="0"), "barrier": simple(MARKERS[8])},
    }
    out.append((lake, [mod("rarity_filter", chance=9), height("uniform", 190, 212)]))
    return out


HEIGHTMAPS = (
    "WORLD_SURFACE_WG",
    "OCEAN_FLOOR_WG",
    "WORLD_SURFACE",
    "OCEAN_FLOOR",
    "MOTION_BLOCKING",
    "MOTION_BLOCKING_NO_LEAVES",
)


def heightmap_probes():
    blobs = [
        ("minecraft:oak_leaves", {"distance": "7", "persistent": "true", "waterlogged": "false"}),
        ("minecraft:water", {"level": "0"}),
        ("minecraft:stone", {}),
        ("minecraft:glass", {}),
    ]
    out = []
    for name, props in blobs:
        feature = ore("ore", 25, name, target=None)
        feature["config"]["targets"][0]["state"] = state(name, **props)
        out.append((feature, [mod("rarity_filter", chance=2), SQUARE, height("uniform", 201, 204)]))
    for i, kind in enumerate(HEIGHTMAPS):
        out.append((marker_feature(i), [mod("count", count=12), SQUARE, mod("heightmap", heightmap=kind)]))
    for i in range(6, 8):
        out.append((ore("ore", 9, MARKERS[i], target=None), [mod("count", count=2), SQUARE, height("uniform", 203, 212)]))
    for i, kind in enumerate(HEIGHTMAPS):
        depth = mod("surface_relative_threshold_filter", heightmap=kind, min_inclusive=1)
        out.append((marker_feature(8 + i), [mod("count", count=4), SQUARE, height("uniform", 198, 208), depth]))
    out.append((marker_feature(14), [mod("count", count=12), SQUARE, mod("surface_water_depth_filter", max_water_depth=0), height("uniform", 190, 190)]))
    out.append((marker_feature(15), [mod("count", count=12), SQUARE, mod("surface_water_depth_filter", max_water_depth=2), height("uniform", 185, 185)]))
    above = [mod("rarity_filter", chance=2), SQUARE, height("uniform", 203, 206)]
    markers = [mod("count", count=24), SQUARE, mod("heightmap", heightmap="WORLD_SURFACE")]
    out.append((ore("scattered_ore", 48, MARKERS[16], target=None), above))
    out.append((marker_feature(17), markers))
    disk = {
        "half_height": 1,
        "radius": 5,
        "state_provider": {"fallback": simple(MARKERS[18]), "rules": []},
        "target": mod("true"),
    }
    out.append(({"type": "minecraft:disk", "config": disk}, above))
    out.append((marker_feature(19), markers))
    return out


def spring(fluid, holes, rocks, below):
    return {
        "type": "minecraft:spring_feature",
        "config": {
            "hole_count": holes,
            "requires_block_below": below,
            "rock_count": rocks,
            "state": state(f"minecraft:{fluid}", falling="true"),
            "valid_blocks": ["minecraft:stone"],
        },
    }


def spring_probes():
    spread = [mod("count", count=250), SQUARE, height("uniform", 0, 110)]
    return [
        (spring("lava", 1, 4, True), spread),
        (spring("lava", 1, 3, False), spread),
        (spring("water", 0, 5, False), [mod("count", count=5), SQUARE, height("uniform", 0, 110)]),
        (spring("lava", 2, 3, True), spread),
    ]


def order_markers():
    out = [state(m) for m in MARKERS]
    out += [
        state(f"minecraft:{c}_glazed_terracotta", facing=f)
        for c in COLORS
        for f in ("north", "south", "east", "west")
    ]
    out += [
        state(f"minecraft:{p}{w}_{k}", axis=a)
        for w in WOODS
        for p in ("", "stripped_")
        for k in ("log", "wood")
        for a in ("x", "y", "z")
    ]
    return out


def dense(node, factor):
    if isinstance(node, dict):
        out = {k: dense(v, factor) for k, v in node.items()}
        if out.get("type") == "minecraft:shifted_noise":
            out["xz_scale"] = out["xz_scale"] * factor
        return out
    return node


def feature_type(feature):
    return feature["type"].split(":")[-1]


def build_datapack(client_jar, stage, world, export=None, preset="normal"):
    files = {}
    with zipfile.ZipFile(client_jar) as jar:

        def load(name):
            return json.loads(jar.read(name))

        version = load("version.json")
        major = version["pack_version"]["data_major"]
        minor = version["pack_version"].get("data_minor", 0)
        settings_file = W + "noise_settings/overworld.json"
        settings = load(settings_file)
        settings["aquifers_enabled"] = False
        settings["ore_veins_enabled"] = False
        settings["surface_rule"] = {"type": "minecraft:block", "result_state": dict(settings["default_block"])}
        biomes = [n for n in jar.namelist() if n.startswith(W + "biome/") and n.endswith(".json")]
        if stage == "RF":
            for name in biomes:
                biome = load(name)
                biome["carvers"] = []
                files[name] = biome
            for name in jar.namelist():
                if not name.startswith(W + "configured_feature/") or not name.endswith(".json"):
                    continue
                feature = load(name)
                kind = feature_type(feature)
                if kind not in SUPPORTED:
                    files[name] = {"type": "minecraft:no_op", "config": {}}
                elif kind == "disk":
                    feature["config"]["target"] = mod("matching_blocks", blocks="minecraft:stone")
                    files[name] = feature
        else:
            router = settings["noise_router"]
            if stage == "IX":
                df = W + "density_function/overworld/"
                for key, name in (("continents", "continents"), ("erosion", "erosion")):
                    router[key] = dense(load(df + name + ".json")["argument"], 16)
                router["ridges"] = dense(load(df + "ridges.json")["argument"], 16)
                router["temperature"] = dense(router["temperature"], 16)
                router["vegetation"] = dense(router["vegetation"], 16)
                router["depth"] = {
                    "type": "minecraft:y_clamped_gradient",
                    "from_y": -64,
                    "to_y": 200,
                    "from_value": 1.3,
                    "to_value": 0.0,
                }
            if stage not in ("OS", "SP"):
                settings["sea_level"] = -64
                router["final_density"] = {
                    "type": "minecraft:y_clamped_gradient",
                    "from_y": 192,
                    "to_y": 208,
                    "from_value": 1.0,
                    "to_value": -1.0,
                }
            if stage == "IX":
                used = set()
                for name in biomes:
                    biome = load(name)
                    biome["carvers"] = []
                    files[name] = biome
                    used.update(f for step in biome["features"] for f in step)
                markers = dict(zip(sorted(used), order_markers(), strict=False))
                for name, block in markers.items():
                    provider = {"type": "minecraft:simple_state_provider", "state": block}
                    feature = {"type": "minecraft:simple_block", "config": {"to_place": provider}}
                    files[W + f"placed_feature/{name.split(':')[1]}.json"] = {
                        "feature": feature,
                        "placement": [SQUARE, height("uniform", -60, 190)],
                    }
                files["markers.json"] = markers
                files[settings_file] = settings
                write_pack(world, export, stage, files, major, minor)
                return
            probes = {"PF": placement_probes, "OR": ore_probes, "OS": surface_ore_probes, "LK": lake_probes, "HM": heightmap_probes, "SP": spring_probes}[stage]()
            ids = []
            for i, (feature, placement) in enumerate(probes):
                files[f"data/mako/worldgen/placed_feature/p{i}.json"] = {"feature": feature, "placement": placement}
                ids.append(f"mako:p{i}")
            for name in biomes:
                biome = load(name)
                biome["carvers"] = []
                biome["features"] = [[], [], [], ids] if name.endswith("/plains.json") else []
                files[name] = biome
            preset_file = W + "world_preset/normal.json"
            world_preset = load(preset_file)
            overworld = world_preset["dimensions"]["minecraft:overworld"]
            overworld["generator"]["biome_source"] = {"type": "minecraft:fixed", "biome": "minecraft:plains"}
            files[preset_file] = world_preset
        files[settings_file] = settings
    write_pack(world, export, stage, files, major, minor)


def write_pack(world, export, stage, files, major, minor):
    pack = os.path.join(world, "datapacks", "stage")
    for root in filter(None, (pack, export)):
        for name, value in files.items():
            path = os.path.join(root, name)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "w") as f:
                json.dump(value, f)
    with open(os.path.join(pack, "pack.mcmeta"), "w") as f:
        json.dump(
            {
                "pack": {
                    "description": f"mako feature oracle stage {stage}",
                    "pack_format": major,
                    "min_format": [major, minor],
                    "max_format": [major, minor],
                }
            },
            f,
        )


class FrozenServer(oracle.Server):
    """Stops ticks before the chunks load, so fluids stay where the features put them."""

    def wait_for(self, text, timeout):
        line = super().wait_for(text, timeout)
        if text == "Done (":
            self.send("tick freeze")
        return line


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--version", default="1.21.11")
    ap.add_argument("--seeds", nargs="+", default=["0", "mako"])
    ap.add_argument("--stages", nargs="+", default=list(STAGES), choices=STAGES)
    ap.add_argument("--radius", type=int, default=8)
    ap.add_argument("--center", type=int, nargs=2, default=[0, 0], metavar=("CX", "CZ"))
    ap.add_argument("--reports")
    args = ap.parse_args()
    oracle.build_datapack = build_datapack
    oracle.Server = FrozenServer
    os.makedirs(args.out, exist_ok=True)
    server_jar, client_jar = oracle.fetch_jars(args.version, args.work)
    if args.reports:
        oracle.run_reports(server_jar, args.reports)
        report = os.path.join(args.reports, "reports", "biome_parameters", "minecraft", "overworld.json")
        with open(report) as f:
            entries = json.load(f)["biomes"]
        with open(os.path.join(args.out, "biome_order.json"), "w") as f:
            json.dump(list(dict.fromkeys(e["biome"] for e in entries)), f)
    chunks = oracle.area(tuple(args.center), args.radius)
    for stage in args.stages:
        export = os.path.join(args.out, f"{stage}.datapack")
        for seed in args.seeds:
            name = f"{seed}-{stage}"
            print(f"seed {seed}, stage {stage}", flush=True)
            root = os.path.join(args.work, f"run-{name}")
            try:
                world = oracle.run_world(server_jar, client_jar, seed, stage, chunks, root, export, "normal")
                oracle.dump(world, seed, stage, chunks, args.out, name, "normal")
            finally:
                log = os.path.join(root, "server.log")
                if os.path.exists(log):
                    shutil.copy(log, os.path.join(args.out, f"{name}.server.log"))
            shutil.rmtree(root)


if __name__ == "__main__":
    sys.exit(main())
