"""Data pack stages for aquifers and ore veins (black-box probes of the real server).

S1 is S0 with aquifers on, S2 is S1 with ore veins on. The AQ_ and VN_ stages replace noise router
entries with constants or with our own noise `minecraft:mako_probe`, so that one rule at a time
shows in the blocks. All values here are our own; vanilla entries come from the jar at run time."""

PROBE_NOISE = "data/minecraft/worldgen/noise/mako_probe.json"

FAR_SURFACE = 1000.0


def probe(scale, factor, offset=0.0, y_scale=None):
    return {
        "type": "minecraft:add",
        "argument1": offset,
        "argument2": {
            "type": "minecraft:mul",
            "argument1": factor,
            "argument2": {
                "type": "minecraft:noise",
                "noise": "minecraft:mako_probe",
                "xz_scale": scale,
                "y_scale": scale if y_scale is None else y_scale,
            },
        },
    }


BURIED = {"preliminary_surface_level": FAR_SURFACE, "erosion": 0.0, "depth": 0.0}
OPEN = {"final_density": -1000.0, **BURIED}
QUIET = {"barrier": 0.0, "fluid_level_spread": 0.0, "lava": 0.0}
LOCAL = {"fluid_level_floodedness": 0.6}
SOLID = {"final_density": 1.0}
SWEEP = probe(0.0371, 1.5, -1.0)
SURFACE = probe(0.0131, 60.0, 50.0, 0.0)

AQUIFER = {
    "S1": {},
    "AQ_GRID": {**OPEN, **QUIET, "fluid_level_floodedness": probe(0.713, 100.0)},
    "AQ_LEVEL": {**OPEN, **QUIET, **LOCAL, "fluid_level_spread": None},
    "AQ_LAVA": {**OPEN, **QUIET, **LOCAL, "fluid_level_spread": None, "lava": None},
    "AQ_FLOOD": {**OPEN, **QUIET, "fluid_level_floodedness": None},
    "AQ_SURF": {**OPEN, **QUIET, "fluid_level_floodedness": probe(0.0713, 1.5), "preliminary_surface_level": SURFACE},
    "AQ_SURFL": {**OPEN, **QUIET, "fluid_level_floodedness": probe(0.0713, 1.5), "fluid_level_spread": None, "preliminary_surface_level": SURFACE},
    "AQ_DARK": {**OPEN, **QUIET, "fluid_level_floodedness": 1.0, "erosion": probe(0.031, 1.0, -0.2), "depth": probe(0.047, 1.0, 0.9)},
    "AQ_BAR0": {**OPEN, **QUIET, **LOCAL, "fluid_level_spread": None, "lava": None, "final_density": SWEEP},
    "AQ_BARN": {**OPEN, **LOCAL, "fluid_level_spread": None, "lava": None, "barrier": None, "final_density": SWEEP},
    "AQ_OPEN": {"final_density": -1000.0},
}

VEINS = {
    "S2": None,
    "VN_CU": {**SOLID, "vein_toggle": 1.0, "vein_ridged": -1.0, "vein_gap": 1.0},
    "VN_FE": {**SOLID, "vein_toggle": -1.0, "vein_ridged": -1.0, "vein_gap": 1.0},
    "VN_RICH": {**SOLID, "vein_toggle": probe(0.0371, 1.0), "vein_ridged": -1.0, "vein_gap": probe(0.0713, 1.0)},
    "VN_ALL": {**SOLID},
}

STAGES = (*AQUIFER, *VEINS)

# A chunk that becomes full runs its waiting fluid updates at once, so lakes have already moved when
# it is saved. Chunks 3 to 5 steps from a force-loaded one stop before that. The server loads
# columns of chunks 8 apart and we read only the untouched ones between them.
COLUMN_STEP = 8
UNTICKED = {
    "minecraft:" + status
    for status in ("carvers", "features", "initialize_light", "light", "spawn", "full")
}


def anchors(chunks):
    return {(cx - (cx - 4) % COLUMN_STEP + d, cz) for cx, cz in chunks for d in (0, COLUMN_STEP)}


def unticked(square):
    return [(cx, cz) for cx, cz in square if (cx - 4) % COLUMN_STEP in (3, 4, 5)]


def apply(stage, settings, files):
    """Edits `settings` (a noise settings file) for `stage`; extra files go into `files`."""
    if stage not in STAGES:
        return False
    settings["aquifers_enabled"] = stage in AQUIFER or stage == "S2"
    settings["ore_veins_enabled"] = stage in VEINS
    changes = AQUIFER.get(stage) or VEINS.get(stage) or {}
    for name, value in changes.items():
        if value is not None:
            settings["noise_router"][name] = value
    files[PROBE_NOISE] = {"firstOctave": 0, "amplitudes": [1.0]}
    return True
