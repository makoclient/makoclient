# Vanilla world generation in the built-in singleplayer servers

Goal from the owner: a singleplayer world in Mako Client has the same terrain as vanilla Java for the same seed. This applies to 1.21.11 (protocol 774) and to 1.8.9. Today both versions use our own generators:

| Version | Where the generator lives today | What it is |
| --- | --- | --- |
| 1.21.11 | `crates/mako-integrated-server/src/v774/terrain.rs` (`TerrainWorld`, value-noise hills, own ores and trees) | Not vanilla. One biome. See `docs/17-minecraft-1-21-11.md`, row "Integrated server: terrain and light" |
| 1.8.9 | `crates/mako-integrated-server/src/overworld.rs` (`Terrain`: `Engine::First` = `legacy_terrain.rs`, `Engine::Second` = `worldgen/` `TerrainV2`, `Engine::Flat` = `flat.rs`). Used by `crates/mako-client/src/sandbox.rs`, `saves.rs` and `lod_source.rs` (far LOD reads `Terrain::surface`) | Not vanilla. Own climate, biomes, trees, ores and carving. `GENERATOR_VERSION = 2` is stored per save |

This plan was written without reading any Minecraft code. Everything below comes from data files in the jar (only their file names and JSON layout were looked at), the Minecraft Wiki, and the projects listed under "References and licenses".

## State (2026-12-30)

The maintainer chose option A: our own generator, data from the player's own game, no official server while playing. M0, M1 and M2 are in `crates/mako-integrated-server/src/v774/worldgen/` (not a `mako-worldgen` crate yet), behind `MAKO_VANILLA_WORLDGEN=1`, off by default.

One thing differs from the branch this came from. cubiomes `tables/btree21wd.h` is, by its own `docs/nptree_c.py`, a dump of the game's biome search tree taken with a debugger. The branch kept the depth-first order of that tree in `biome_order.txt` to decide exact ties. That file is not stored; ties follow report order, so some tie cells differ from vanilla. Bringing it back needs the maintainer's decision.

## Clean-room rules for this work

These rules add to `CONTRIBUTING.md` and `docs/17-minecraft-1-21-11.md`. They apply to every PR in this plan.

- Never read, decompile, search or paste Minecraft code or bytecode. This also bans MCP, Yarn, Mojang-mapped sources, "Minecraft source" repos, and the source of any project that ports game code class by class (see the excluded list below).
- Do not write formulas from memory of game code. Every constant and formula in the generator must cite one of: a JSON file read at runtime, a wiki page (with its revision id), a public algorithm, a permitted reference project (file and line), or a black-box measurement from the oracle (scenario name and result file).
- Agent briefs (Devin, Codex, subagents) for this work must quote these rules. The log audit from `agents-clean-room` applies before every merge.
- Worldgen data (JSON and NBT under `data/minecraft/`) is read at runtime from the player's own jar. It is never committed, not even in tests. Test fixtures are produced in CI from the downloaded jar.
- Golden worlds made by the vanilla server stay out of git. Only per-chunk hashes and our own small hand-written cases are committed.

## 1. What is data and what is behaviour (1.21.11)

Counted in the 1.21.11 client jar (`data/minecraft/worldgen/`):

| Kind | Files | Read at runtime |
| --- | --- | --- |
| `noise_settings` | 7 (overworld, large biomes, amplified, nether, end, caves, floating islands) | Yes. Overworld: `min_y -64`, `height 384`, `size_horizontal 1`, `size_vertical 2`, `sea_level 63`, `aquifers_enabled`, `ore_veins_enabled`, `legacy_random_source false`, a 15-entry `noise_router`, and a surface rule tree (137 `condition`, 100 `block`, 48 `sequence`, 39 `biome`, 33 `noise_threshold`, 23 `stone_depth`, 20 `water`, 10 `y_above`, 5 `steep`, 4 `not`, 3 `hole`, 2 `vertical_gradient`, 2 `bandlands`, 1 `above_preliminary_surface`, 1 `temperature`) |
| `density_function` | 35 named functions. Types used in them and in the router: `add`, `mul`, `noise`, `shifted_noise`, `shift_a`, `shift_b`, `spline`, `y_clamped_gradient`, `range_choice`, `clamp`, `abs`, `square`, `cube`, `min`, `max`, `half_negative`, `quarter_negative`, `squeeze`, `invert`, `interpolated`, `flat_cache`, `cache_2d`, `cache_once`, `blend_alpha`, `blend_offset`, `blend_density`, `old_blended_noise`, `weird_scaled_sampler`, `end_islands`, `find_top_surface` | Yes (graph). The meaning of each type is behaviour |
| `noise` | 60 (`firstOctave` and `amplitudes` each) | Yes. How a noise is built from them is behaviour |
| `biome` | 65 (climate values, carvers, feature list per step, spawners) | Yes |
| `multi_noise_biome_source_parameter_list` | 2, and both are only `{"preset": ...}` | No. The overworld table (7,593 entries) is not in the jar data. The server jar data generator writes it to `reports/biome_parameters/minecraft/overworld.json`. The launcher already runs the data generator for 1.21.11 (`.../versions/1.21.11/reports/`), so we read it from there |
| `configured_feature` | 224, of 57 types: `tree` 39, `ore` 30, `random_patch` 24, `random_selector` 21, `flower` 9, `spring_feature` 6, `vegetation_patch` 6, `disk` 5, `block_pile` 5, `fallen_tree` 5, then `lake`, `monster_room`, `geode`, `iceberg`, `fossil`, `large_dripstone`, `dripstone_cluster`, `bamboo`, `kelp`, `seagrass`, `sculk_patch`, `root_system`, `ice_spike`, huge mushrooms, `desert_well`, `blue_ice`, `freeze_top_layer`, `vines`, `multiface_growth`, plus nether and end types | Config yes. Each type's algorithm is behaviour |
| Tree placers (inside `tree` configs) | Trunk/foliage pairs: straight/blob 16, fancy/fancy 6, dark_oak 5, upwards_branching/random_spread 2, giant/mega_pine 2, cherry 2, straight/spruce, straight/pine, mega_jungle/jungle, straight/bush, bending/random_spread, forking/acacia. Decorators: beehive, place_on_ground, leave_vine, trunk_vine, cocoa, alter_ground, attached_to_leaves, pale_moss, creaking_heart | Config yes, algorithm is behaviour |
| `placed_feature` | 258. Modifiers: `biome` 204, `in_square` 191, `count` 126, `heightmap` 108, `height_range` 82, `block_predicate_filter` 57, `rarity_filter` 54, `surface_water_depth_filter` 25, `random_offset` 10, `environment_scan` 9, `count_on_every_layer` 8, `noise_threshold_count` 6, `noise_based_count` 4, `surface_relative_threshold_filter` 3, `fixed_placement` 1 | Config yes, modifier semantics are behaviour |
| `configured_carver` | 4 (`cave` 2, `canyon` 1, `nether_cave` 1) | Config yes, carver algorithms are behaviour |
| `structure` | 34: `jigsaw` 10 (villages, outposts, bastions, ancient city, trail ruins, trial chambers), `ruined_portal` 7, `shipwreck` 2, `ocean_ruin` 2, `mineshaft` 2, and one each of stronghold, monument, mansion, fortress, end city, desert pyramid, jungle temple, swamp hut, igloo, buried treasure, nether fossil | Config yes. Every non-jigsaw type is a hard-coded piece generator |
| `structure_set` | 20 (`random_spread` 19, `concentric_rings` 1) | Yes. Placement math is behaviour |
| `template_pool` | 188 | Yes. The jigsaw assembly algorithm is behaviour |
| `processor_list` | 40 (`rule` 35, `protected_blocks` 7, `block_rot` 6, `capped` 4) | Yes. Processor semantics are behaviour |
| Structure templates | 1,202 `.nbt` files under `data/minecraft/structure/` | Yes (NBT reader needed) |
| Tags | 91 under `data/minecraft/tags/worldgen/` (biome tags used by `biome` placement and structures) | Yes |

Hard-coded behaviour that only docs or measurements can give: random sources and seeding, the noise implementations, density-function semantics, cell interpolation, aquifers, ore veins, how the surface rule context is computed (surface depth, stone depth, steepness, water height), biome lookup in climate space and the per-block biome zoom, feature order and seeding, each feature and placer algorithm, carvers, structure placement, piece generators, and jigsaw assembly.

## 2. Public specs per piece (1.21.11)

Ratings: **exact** = a public source is precise enough for bit-identical output. **fit** = the shape is public and the rest can be measured with oracle probes (section 4) until it matches; expect exact in the end, but it is not proven. **approx** = looks vanilla, will not match block for block without information we do not have. **unknown** = no usable source yet.

| Piece | Source | Rating |
| --- | --- | --- |
| World seed from text (`String.hashCode`), numeric seed parse | Java SE Javadoc for `String.hashCode` | exact |
| Xoroshiro128++ | Blackman and Vigna, reference C (public domain) | exact |
| Seed upgrade from 64 to 128 bits, `nextInt(bound)`, `nextDouble`, `nextFloat`, skipping | cubiomes `rng.h` (`xSetSeed`, `xNextInt`, `xNextDouble`, `xNextFloat`, `xSkipN`) | exact |
| Java LCG (`java.util.Random`) for the legacy paths | Java SE Javadoc for `java.util.Random` (the algorithm is part of the spec); cubiomes `rng.h` | exact |
| Per-noise seeding from the MD5 of the noise id (`minecraft:temperature` and so on) | cubiomes `biomenoise.c` (comments and constants show MD5 of the name XORed into the positional seed); RFC 1321 for MD5. The rule must be checked against a noise that cubiomes does not cover before we rely on it for all 60 | exact for the climate noises, fit for the rest |
| Perlin octave ("improved noise"), octave stacks, normal (double Perlin) noise with `firstOctave` and `amplitudes` | Ken Perlin 2002 improved noise (reference Java published by Perlin); cubiomes `noise.c` (`xPerlinInit`, `xOctaveInit`, `xDoublePerlinInit`, `samplePerlin`, `sampleDoublePerlin`) | exact |
| `old_blended_noise` (min/max/main octave stacks) | cubiomes `SurfaceNoise` and `sampleSurfaceNoise` (used for the End and approximate heights); parameters from `density_function/overworld/base_3d_noise.json` | exact (verify smear factor with a probe) |
| `spline` evaluation | cubiomes `biomenoise.c` spline evaluation (float math); points and derivatives from the JSON | exact |
| `shift_a`, `shift_b`, `shifted_noise` | Wiki "Density function" (sample positions and the x4 factor); cubiomes climate sampling uses the same shift | exact |
| Simple ops: `add`, `mul`, `min`, `max`, `abs`, `square`, `cube`, `clamp`, `range_choice`, `half_negative`, `quarter_negative`, `squeeze`, `invert`, `y_clamped_gradient` | Wiki "Density function" gives the formulas (for example `squeeze`: clamp to [-1, 1], then x/2 - x^3/24) | exact |
| `blend_alpha`, `blend_offset`, `blend_density` | Wiki marks them "more information needed". For new worlds with no old chunks they should be neutral (alpha 1, offset 0, density = input) | fit (one probe confirms) |
| `end_islands` | cubiomes `EndNoise` (End island height) | exact |
| `weird_scaled_sampler` (cave noise rarity mappers) | Wiki gives the two mapper names and output ranges only | fit |
| `find_top_surface` (new in 1.21.x) | Wiki "Density function" lists fields | fit |
| `interpolated` and the cell grid (4 x 8 x 4 blocks for the overworld from `size_horizontal 1`, `size_vertical 2`), `flat_cache` and `cache_2d` sample positions | Wiki "Noise settings" (cell size = 4 x size); interpolation order and the quart position used by `flat_cache` must be measured | fit |
| Wiki pages describe the newest release, not 1.21.11 | The "Density function" page already lists 26.x renames (`upscale`, `end_outer_islands`). Always read the page revision from before 1.21.11's successor, and record the revision id | note |
| Climate sampling (temperature, vegetation, continentalness, erosion, depth, ridges) | cubiomes `sampleBiomeNoise` / `sampleClimatePara` | exact |
| Biome lookup in the 7-D parameter space (closest entry, tie-break, the search tree) | cubiomes builds the same result from a pre-built tree (`MC_1_21_WD` is its newest table). Build our tree from the report and check it against cubiomes on millions of points. If the 1.21.11 table differs from cubiomes' newest, results on exact ties are the risk | exact (verify) |
| Per-block biome zoom (the jitter that maps a block to one of 8 quart cells, with the SHA-256 of the seed sent in Login) | cubiomes `voronoiAccess3D` and `getVoronoiSHA`; FIPS 180-4 for SHA-256 | exact |
| Aquifers | Wiki "World generation" and "Noise settings": cell sizes 16 x 40 x 16 and 64 x 40 x 64, lava below Y -55, flood thresholds, router inputs (`fluid_level_floodedness`, `fluid_level_spread`, `lava`, `barrier`). The nearest-cell search, cell jitter and pressure formula are not given | fit at best, likely approx |
| Ore veins | Router functions are JSON (`vein_toggle`, `vein_ridged`, `vein_gap`). Wiki "Ore vein": Y ranges, ore types, about 2 % raw blocks, gap range. Block choice randomness is not given | fit |
| Surface rules | Rule tree is JSON; condition list on wiki "Material rule". The context values (surface depth noise and its random part, secondary depth, stone depth above/below, steep test, water height with offset, `hole`) are described, not specified. `bandlands` clay band table and the eroded badlands and frozen ocean extras are hard-coded with no spec | fit for most rules, approx for badlands bands and icebergs |
| Generation statuses and their order | Wiki "World generation" (empty, structure_starts, structure_references, biomes, noise, surface, carvers, features, light, spawn, full) | exact |
| Feature seeding per chunk (population seed, then `+ index + 10000 * step`) | cubiomes `finders.c` `getPopulationSeed` and the decorator salts it uses (for example desert well 40002, geode 20002) | exact |
| Feature order inside a step (one global order built from all biome feature lists) | Not documented. Can be checked with cubiomes' two known indices and probes | fit |
| Placement modifiers | Wiki "Placed feature" (fields and intent); `count`, `in_square`, `rarity_filter`, `heightmap`, `biome` are simple. RNG call order and the `height_range` distributions (uniform, trapezoid, biased, very biased) must be measured | fit |
| Ore feature (blob shape) and scattered ore | Not documented beyond size/count | approx |
| Trees: 12 trunk placers, 12 foliage placers, 9 decorators | Wiki "Tree" describes shapes, not RNG order | approx (straight trunk + blob foliage likely fit) |
| Other 50 feature types (lakes, dungeons, geodes, dripstone, kelp, icebergs and so on) | Wiki describes outcomes only | approx |
| Carvers (`cave`, `canyon`) | Wiki "Cave", "Ravine" describe sizes; the worm walk is not given | approx |
| Structure positions (`random_spread`: linear/triangular, salts, frequency reduction, exclusion zones; strongholds) | cubiomes `getStructurePos`, `getStructureConfig`, stronghold iterator; salts and spacings from `structure_set` JSON; wiki "Structure set" | exact for positions |
| Structure variants (rotation, village type, ruined portal type) | cubiomes `getVariant` | exact for what cubiomes covers |
| Jigsaw assembly (pool choice, connector matching, bounding-box checks, depth limits) | Wiki "Jigsaw structure" and "Jigsaw Block" describe the rules, not the RNG order | approx |
| Non-jigsaw piece generators (stronghold, mineshaft, fortress, monument, mansion, ocean ruins, shipwreck, igloo, temples) | cubiomes has End City pieces only; the rest is prose on the wiki | approx; single-template ones (igloo top, swamp hut, desert well, shipwreck, ruined portal) fit |
| Structure templates and processors | NBT from the jar, processor JSON; `rule`, `block_rot` (uses a positional random), `protected_blocks`, `capped` | fit |

Honest summary: terrain density, climate, biomes, biome zoom, structure positions and feature seeding can be exact from public sources. Aquifers, ore veins, surface context and placement modifiers need black-box measurement. Feature shapes, carvers, jigsaw assembly and most piece generators depend on the exact order of random calls inside hard-coded code. No public source has that, so they stay approximate unless the owner picks option B in section 6.

## 3. 1.8.9

1.8.9 is not data-driven. The chunk generator has fixed noise sets, a biome layer stack, a surface pass, two carvers (caves and ravines), structure generators (villages, strongholds, mineshafts, temples, monuments), and a population pass (lakes, dungeons, ores, trees, plants, springs, snow).

| Piece | Public material | Rating |
| --- | --- | --- |
| Seed and LCG | Java SE Javadoc (`String.hashCode`, `java.util.Random`) | exact |
| Biome layers (continent, zoom, island, temperature, edge, hills, rivers, shore, smooth, voronoi zoom) | cubiomes `layers.c` / `generator.c` with `MC_1_8_9` | exact |
| Terrain noise primitives (Java LCG Perlin, octave stacks) | cubiomes `perlinInit`, `octaveInit`, `SurfaceNoise` (min 16, max 16, main 8, surface 4, depth 16 octaves) | exact |
| Terrain parameters | Wiki "Old Customized": coordinate scale 684.412, height scale 684.412, upper and lower limit scale 512, depth noise scale 200/200 exponent 0.5, main noise scale 80/160/80, base size 8.5, stretch Y 12, biome depth/scale weight 1 and offset 0, sea level 63. Wiki "Biome" history pages give each 1.8 biome's base height and variation | parameters exact |
| How those combine into density (biome weight kernel, depth noise transform, min/max lerp by main noise, top slide), and the 4 x 8 x 4 interpolation | Not public. The "Customized" world type lets us change one parameter at a time on the real server and watch the result | fit |
| Surface pass (top and filler depth, stone noise, bedrock floor, mesa bands, extreme hills and mega taiga variants) | Not public beyond outcomes | fit for plains-like biomes, approx for mesa |
| Caves and ravines | Wiki prose | approx |
| Structure positions (village, temples, monument, stronghold rings, mineshaft chance) | cubiomes with `MC_1_8_9` | exact |
| Structure pieces | Wiki prose | approx |
| Population seed | cubiomes `getPopulationSeed` (1.8 branch) | exact |
| Population order and counts | Ore sizes, tries and height ranges from wiki "Old Customized" (dirt 33/10/0-256, gravel 33/8, granite/diorite/andesite 33/10/0-80, coal 17/20/0-128, iron 9/20/0-64, gold 9/2/0-32, redstone 8/8/0-16, diamond 8/1/0-16, lapis 7/1 centre 16 spread 16), dungeon count 7, water lake rarity 4, lava lake rarity 80. Order and per-biome decorator counts are not public | fit for counts, order by probes |
| Ore blob shape, tree shapes, lakes, dungeons | Not public beyond outcomes | approx |

How far 1:1 goes for 1.8.9: biomes and structure positions exact. Terrain shape (stone, air, water) very likely exact after fitting, because the parameters are public and the Customized preset lets us isolate each one. Surface mostly exact. Caves, ravines, ores, trees and structure pieces approximate. A cave carved in a different place also changes ores and trees near it, so expect "same world at a glance" and block-exact terrain above Y 40 away from caves.

## 4. Verification without reading code

No mod is needed. We run the real server jar, let it write region files, and compare.

### 4.1 Golden worlds

New tool `tools/worldgen-oracle/` (Python, like `tools/oracle-ui-shots.sh` helpers):

1. Gets the server jar the same way CI already does (`tools/fetch-minecraft-files.sh`, 1.21.11 and 1.8.9).
2. Makes a world folder with `server.properties` (`level-seed`, `level-type`, `generate-structures`, `enable-rcon`, `online-mode=false`, `spawn-protection=0`, `view-distance=2`).
3. For a stage (below) writes a datapack (1.21.11) or `generator-settings` JSON (1.8.9) into the world before the first start.
4. 1.21.11: RCON `forceload add` on a fixed square (for example chunks -16..15, which is 1,024 chunks in four commands), waits until the region files stop growing, `save-all flush`, `stop`. 1.8.9 has no `forceload`: the server generates the spawn area (25 x 25 chunks) on start; more areas come from moving the spawn with `setworldspawn` and restarting, or from a headless `mako-protocol` bot that teleports in creative.
5. Writes per-chunk records: block states per section, biomes (1.21.11: 4 x 4 x 4 palette; 1.8.9: 256 bytes), heightmaps, and 1.21.11 `structures.starts` (piece list with ids, boxes and rotation). The region and chunk formats are documented on the wiki ("Region file format", "Chunk format", "NBT format").

Runs on CI (GitHub-hosted runners) or the Proxmox runner, never on the laptop. Raw region files are a CI cache keyed by jar hash, seed and stage. The repo gets only `crates/mako-worldgen/tests/golden/<version>/<seed>-<stage>.hashes` (one 64-bit hash per section).

### 4.2 Stages (1.21.11 datapacks, made at test time from the jar's own JSON)

The script reads the vanilla JSON from the jar, changes it, and writes it into the test world's `datapacks/` folder. Nothing is committed.

| Stage | Change from vanilla | Checks |
| --- | --- | --- |
| S0 shape | Surface rule replaced by `default_block` only, aquifers and ore veins off, every biome's carvers and features emptied, structure sets removed | Density, interpolation, sea level |
| S1 aquifers | S0 with aquifers on | Aquifer fluids |
| S2 veins | S1 with ore veins on | Ore veins |
| S3 surface | S2 with the vanilla surface rule | Surface rules, biome zoom |
| S4 carvers | S3 with vanilla carvers | Caves, canyons |
| S5.n features | S4 with features of step 0..n only | One feature step at a time |
| S6.k structures | Full features plus one structure set at a time | Placement and pieces |
| Full | Vanilla, no datapack | Everything |

Probe packs answer single questions. Example: to read noise `N` at column (x, z), set `final_density = add(mul(N, 64), y_clamped_gradient(...))` so the surface height in that column equals `64*N` plus a known line; shifting the line in several runs gives more bits. Same trick for `weird_scaled_sampler`, `flat_cache` positions, interpolation order and the blend functions. Biomes can be read directly from the chunk biome palette.

1.8.9 stages use the Customized preset JSON (`level-type=CUSTOMIZED`, `generator-settings`): caves, ravines, lakes, dungeons and structures off, ore tries 0, then on one by one. Setting `biomeDepthWeight`, `biomeScaleWeight` or noise scales to special values isolates parts of the density formula. A fixed single biome (`fixedBiome`) removes biome blending while we fit the noise.

### 4.3 Compare

New test target in `crates/mako-difftest` (`tests/worldgen_1211.rs`, `tests/worldgen_189.rs`), skipped when the golden cache is missing (env `MAKO_WORLDGEN_GOLDEN`):

- Generates the same chunks with our generator and the same stage settings.
- Compares every block and biome cell. The report lists exact chunks in percent, mismatches per kind (solid/air, fluid, surface block, ore, feature block, structure block), the first 20 mismatching positions per chunk, and a top-down PNG heat map.
- Inner chunks only (2-chunk margin), because features write into neighbours. Vanilla's result can depend on which neighbour was decorated first. We generate in the same order (spiral from the origin) and report mismatches next to chunk borders separately as "order-sensitive".
- CI keeps a ratchet: the exact-chunk percent per stage may never drop. A milestone is done when its stage is at 100 % for at least 5 seeds (0, 1, -1, a text seed, a random 64-bit seed), each over 1,024 chunks, for normal, large biomes and amplified where they apply.
- Unit tests compare our noises, climate and biome lookup with cubiomes on random points (cubiomes built as a test-only C dependency, or its outputs saved as a test table).

### 4.4 In CI

`.github/workflows/worldgen-oracle.yml` runs the comparison for pull requests and on `main` when the generator, the oracle, the test, its limits or the workflow change: stages B0 and S0, three seeds, three areas. The job summary has the identical share and the time per chunk for each. The real server's worlds are kept in the Actions cache under the jars' hashes, the oracle script, the seeds, the stages and the areas, so the server only starts when one of them changes. A missing world, a stage without a limit, or a share below its limit fails the run. More seeds, areas and the `P_` probes run by hand (`gh workflow run worldgen-oracle.yml`). A new stage adds its name to the workflow and a line to `ratchet.txt`.

## 5. Milestones

Code goes into a new crate `crates/mako-worldgen` (no game data inside). Modules: `rng`, `noise`, `density` (parser and compiler), `climate`, `chunk_noise`, `aquifer`, `surface`, `carver`, `feature`, `structure`, `legacy189`. The integrated server calls it through the existing `Terrain` (1.8.9) and `TerrainWorld` (1.21.11) entry points.

Save compatibility: 1.8.9 adds `Engine::Vanilla` and raises `GENERATOR_VERSION` to 3 for new worlds only; old saves keep 1 or 2. 1.21.11 stores chunk diffs against the generator (`chunk_diff`, `apply_chunk`), so `WorldMetaV774` gets a `generator` field (missing = current own generator) and a format bump. Old worlds keep the old generator.

| # | Milestone | Content | Size |
| --- | --- | --- | --- |
| M0 | Oracle harness | `tools/worldgen-oracle`, region and NBT reader, hash files, compare test, cubiomes test table, CI job | ~1,500 lines, 1 week |
| M1 | 1.21.11 terrain shape (first milestone) | RNG, noises, all density types, JSON loader for `noise_settings`, `density_function`, `noise`, compiler to a flat program, cell interpolation, `default_block` / `default_fluid` at sea level. Target: S0 100 % | ~3,000 lines, 2-3 weeks |
| M2 | 1.21.11 biomes | Report loader, climate search tree, biome zoom, biome palette in chunk packets, biome registry ids in `registries.rs` | ~1,000 lines, 1 week |
| M3 | Surface rules | Rule tree compiler, context values, bandlands, steep, water. Target: S3 minus aquifers | ~1,500 lines, 2 weeks |
| M4 | Aquifers and ore veins | S1, S2 | ~1,000 lines, 2-3 weeks (fitting) |
| M5 | Carvers | Cave and canyon carvers, carver masks, aquifer interplay | ~800 lines, 2 weeks, approximate first |
| M6 | Feature framework and ores | Feature seeding, global order, placement modifiers, heightmaps, block predicates, `ore`, `scattered_ore`, `disk`, `simple_block`, `random_patch`, `spring_feature`, `freeze_top_layer` | ~2,500 lines, 3 weeks |
| M7 | Trees and plants | Placers and decorators, then the remaining vegetation features, `lake`, `monster_room`, `geode`, dripstone, underwater features | ~4,000 lines, 4-6 weeks |
| M8 | Structures | Positions (exact), NBT templates, processors, single-template structures, jigsaw assembler, then piece generators (stronghold, mineshaft, monument, mansion) | ~5,000 lines, 6-8 weeks |
| M9 | 1.8.9 biomes and terrain | Layer stack, legacy noises, density fit, surface pass, `Engine::Vanilla`, LOD surface from the same generator | ~2,500 lines, 3 weeks |
| M10 | 1.8.9 carvers, population, structures | Caves, ravines, lakes, dungeons, ores, trees, plants, structure positions and pieces | ~4,000 lines, 4-6 weeks |
| M11 | Nether and End (1.21.11) | Same framework, data already loaded | ~1,000 lines, 2 weeks |

After M1, M2 and M3 a 1.21.11 world already has vanilla hills, biomes and surface for the same seed. That is the first point worth showing players. Old-style trees and ores can stay as a stopgap until M6 and M7.

## 6. Option B: run the player's vanilla server jar for generation

Only for the parts we cannot match (feature shapes, carvers, jigsaw, pieces), the owner can choose to generate with the vanilla server jar the launcher already downloads, which needs Java. Running the jar is not reading its code, so it stays inside the clean-room rules. The integrated server would start the jar headless on a private port and keep Mako's own server logic. Costs: a JVM next to the game (about 1 GB), slower world start, Java required for singleplayer, and 1.8.9 needs a Java version that still runs that jar. This plan assumes option A (own generator). B is listed so the owner can decide where approximate is not good enough.

## 7. Performance

Vanilla takes tens of milliseconds per chunk on one core. Ours should be at least 5 times faster per core and use every core.

- Compile the density-function graph once per world into a flat program: constants folded, shared subtrees evaluated once (the `cache_once` markers show where), 2-D subtrees (`flat_cache`, `cache_2d`, everything that does not read Y) moved out to one evaluation per quart column.
- Evaluate in batches. Cell corners of a chunk are 5 x 49 x 5 points for the overworld; evaluate a whole Y column of corners per call so noise sampling runs over arrays. Interpolate blocks from corners in a second pass.
- Noise: one permutation table per octave (256 bytes) plus gradients. Sample 4 or 8 points per call with portable SIMD (`std::simd` when stable, otherwise the `wide` crate, zlib/Apache/MIT). Skip octaves whose amplitude is 0 (many `noise` files have zeros).
- Bit-exactness and SIMD: only plain IEEE add, sub, mul, div, sqrt; no fused multiply-add, no fast-math, no reordered sums; floor and int conversion with Java semantics; splines in f32 like the reference. Every SIMD path has a scalar twin and a test that both give identical bits.
- Biome search: a flat array tree with the last-result cache vanilla is known to use (cubiomes shows it). Biomes are computed per quart cell, 4 x 24 x 4 per chunk section column.
- Threads: chunk noise and surface are independent per chunk and run on `rayon` (already in the workspace). Features and structures need neighbours, so they run in waves (3 x 3 groups with a two-chunk dependency), still in parallel across groups.
- Caches: per-world structure starts per region, per-chunk heightmaps and noise columns kept for the 3 x 3 feature window and then dropped. A small LRU for `preliminary_surface_level` columns because far LOD (`lod_source.rs`) asks for surface heights far away.
- Benchmarks: extend `crates/mako-integrated-server/benches/terrain.rs` with chunks per second per stage. Run them on the Proxmox runner (`pve-cargo`), not the laptop.

## References and licenses

Use:

| Reference | License | Use |
| --- | --- | --- |
| Minecraft Wiki (Density function, Noise settings, Noise, Biome, World generation, Material rule, Ore vein, Placed feature, Configured feature, Structure set, Jigsaw structure, Old Customized, World seed, Chunk format, Region file format, NBT format) | CC BY-NC-SA 3.0 | Facts and constants only. No text copied into the repo. Record page revisions for 1.21.11 |
| cubiomes (github.com/Cubitect/cubiomes) | MIT (checked: LICENSE and GitHub API) | RNG, noise, climate, biome tree, biome zoom, 1.8.9 layers, structure positions, variants, population seed. The owner named it as allowed. Its README does not say how it was derived. Code taken from it needs a `THIRD_PARTY_NOTICES.md` entry |
| Java SE Javadoc (`java.util.Random`, `String.hashCode`) | Public specification | LCG and text seeds |
| Xoroshiro128++ and SplitMix64 reference C (Blackman, Vigna) | Public domain | RNG |
| Ken Perlin, "Improving Noise" (2002) and its reference code | Published algorithm | Perlin noise |
| RFC 1321 (MD5), FIPS 180-4 (SHA-256); crates `md-5` and `sha2` | RFC / public standard; crates MIT or Apache-2.0 (`sha2` is already a dependency) | Noise seeding, biome zoom seed |
| `rayon`, `wide` | MIT or Apache-2.0 (`wide`: zlib, Apache-2.0 or MIT) | Threads, SIMD |

Do not use:

| Project | License | Why not |
| --- | --- | --- |
| Pumpkin (Rust server with vanilla worldgen) | GPL-3.0 | GPL, and a port of game code |
| Amidst | GPL-3.0 | GPL |
| misode/deepslate, jacobsjo/mc-datapack-map | MIT | File and class names (`NoiseChunk`, `RandomState`, `MaterialSystem`, `Aquifer`) follow the game's own structure, so they look like ports of game code. Not clean room |
| SeedFinding `mc_terrain_java`, `mc_biome_java`, `mc_feature_java`, KaptainWutax SeedUtils | MIT | Same concern: built around the game's class layout and old mappings. Do not read unless the owner clears them |
| MCP, Yarn, Mojang mappings, any decompiled source | n/a | Banned by the clean-room rules |
| Chunkbase | Proprietary | Closed; may be used by hand as a visual spot-check only |
