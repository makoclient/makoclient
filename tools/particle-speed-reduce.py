#!/usr/bin/env python3
"""Reduces the oracle's recordings of particle packets sent with a speed (scenarios/*-particles-speed)
to the start velocities that the difftests `particle_speed_1211` and `particle_speed_189` read.

    tools/particle-speed-reduce.py 1211 <oracle-traces dir> <out.json>
    tools/particle-speed-reduce.py 189 <oracle-traces dir> <out.json>
"""
import json
import struct
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCEN = ROOT / "crates/mako-difftest/scenarios"

IDS = {
    name: number
    for number, name in [
        (0, "angry_villager"), (1, "block"), (3, "bubble"), (4, "cloud"), (5, "copper_fire_flame"),
        (6, "crit"), (7, "damage_indicator"), (8, "dragon_breath"), (9, "dripping_lava"),
        (10, "falling_lava"), (11, "landing_lava"), (12, "dripping_water"), (13, "falling_water"),
        (14, "dust"), (15, "dust_color_transition"), (16, "effect"), (18, "enchanted_hit"),
        (19, "enchant"), (20, "end_rod"), (21, "entity_effect"), (24, "gust"), (25, "small_gust"), (29, "falling_dust"),
        (30, "firework"), (31, "fishing"), (32, "flame"), (33, "infested"), (34, "cherry_leaves"),
        (35, "pale_oak_leaves"), (36, "tinted_leaves"), (37, "sculk_soul"), (38, "sculk_charge"),
        (39, "sculk_charge_pop"), (40, "soul_fire_flame"), (41, "soul"), (43, "happy_villager"),
        (44, "composter"), (45, "heart"), (46, "instant_effect"), (47, "item"), (50, "item_slime"),
        (51, "item_cobweb"), (52, "item_snowball"), (53, "large_smoke"), (54, "lava"),
        (55, "mycelium"), (56, "note"), (57, "poof"), (58, "portal"), (59, "rain"), (60, "smoke"),
        (61, "white_smoke"), (62, "sneeze"), (63, "spit"), (64, "squid_ink"), (66, "totem_of_undying"),
        (67, "underwater"), (68, "splash"), (69, "witch"), (70, "bubble_pop"), (71, "current_down"),
        (72, "bubble_column_up"), (73, "nautilus"), (74, "dolphin"), (75, "campfire_cosy_smoke"),
        (76, "campfire_signal_smoke"), (77, "dripping_honey"), (78, "falling_honey"),
        (79, "landing_honey"), (80, "falling_nectar"), (81, "falling_spore_blossom"), (82, "ash"),
        (83, "crimson_spore"), (84, "warped_spore"), (85, "spore_blossom_air"),
        (86, "dripping_obsidian_tear"), (87, "falling_obsidian_tear"), (88, "landing_obsidian_tear"),
        (89, "reverse_portal"), (90, "white_ash"), (91, "small_flame"), (92, "snowflake"),
        (93, "dripping_dripstone_lava"), (94, "falling_dripstone_lava"),
        (95, "dripping_dripstone_water"), (96, "falling_dripstone_water"), (97, "glow_squid_ink"),
        (98, "glow"), (99, "wax_on"), (100, "wax_off"), (101, "electric_spark"), (102, "scrape"),
        (104, "egg_crack"), (105, "dust_plume"), (106, "trial_spawner_detection"),
        (107, "trial_spawner_detection_ominous"), (108, "vault_connection"), (109, "dust_pillar"),
        (110, "ominous_spawning"), (111, "raid_omen"), (112, "trial_omen"), (113, "block_crumble"),
        (114, "firefly"),
    ]
}


def own_particles(particles, name, expected):
    def other(cls):
        return (
            (cls.endswith("SmokeParticle") and "smoke" not in name)
            or (cls.startswith("DripParticle") and name.split("_")[0] not in ("dripping", "falling", "landing"))
            or (cls.endswith("SplashParticle") and name not in ("splash", "fishing"))
        )

    classes = Counter(p["class"].split(".")[-1] for p in particles)
    own = [(abs(n - expected), c) for c, n in classes.items() if not other(c)]
    if not own:
        return []
    cls = min(own)[1]
    return [p for p in particles if p["class"].split(".")[-1] == cls][:expected]


def rows_1211(source):
    rows = {}
    for path in sorted((SCEN / "1.21.11-particles-speed").glob("*.json")):
        scenario = json.loads(path.read_text())
        ticks = json.loads((source / path.name).read_text())["ticks"]
        first = {}
        for t in ticks:
            for p in t.get("particles", []):
                first.setdefault(p["uid"], (t["tick"], p))
        for event in scenario["events"]:
            parts = event["commands"][0].split(" ")
            name = parts[1].split("{")[0].removeprefix("minecraft:")
            born = [p for tick, p in first.values() if tick == event["tick"] + 1]
            many = parts[-2] != "0"
            mine = own_particles(born, name, max(int(parts[-2]), 1))
            if not mine or (name == "dust_pillar" and not many):
                continue
            rows[name, many] = (
                {
                    "name": name,
                    "id": IDS[name],
                    "many": many,
                    "v": [
                        [round(p.get(axis, 0.0), 6) for axis in ("xd", "yd", "zd")]
                        for p in mine
                    ],
                }
            )
    return list(rows.values())


def rows_189(source):
    def double(text):
        return struct.unpack(">d", bytes.fromhex(text.zfill(16)))[0]

    scenario = json.loads((SCEN / "1.8.9-particles-speed/speed.json").read_text())
    trace = json.loads((source / "speed.json").read_text())
    ticks = trace["ticks"] if isinstance(trace, dict) else trace
    born_at = {}
    for i, t in enumerate(ticks):
        born_at[t.get("tick", i)] = t.get("hit_particles", [])
    rows = []
    for event in scenario["events"]:
        packet = bytes.fromhex(event["client_particle"])
        number, count = struct.unpack(">i", packet[:4])[0], struct.unpack(">i", packet[33:37])[0]
        name = {5: "splash", 6: "fishing", 11: "smoke", 12: "smoke"}.get(number, "")
        born = own_particles(born_at.get(event["tick"], []), name, max(count, 1))
        if not born:
            continue
        rows.append(
            {
                "packet": event["client_particle"],
                "v": [
                    [round(double(p[axis]), 6) for axis in ("vx", "vy", "vz")]
                    for p in born
                ],
            }
        )
    return rows


def main():
    rows = {"1211": rows_1211, "189": rows_189}[sys.argv[1]](Path(sys.argv[2]))
    out = Path(sys.argv[3])
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(rows, separators=(",", ":")) + "\n", newline="\n")
    print(len(rows), "rows")


if __name__ == "__main__":
    main()
