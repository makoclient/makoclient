# 1.21.11 worldgen: the decoration engine

Companion to [2026-12-10-vanilla-worldgen.md](2026-12-10-vanilla-worldgen.md). It covers the order of features, their seeds, the placement modifiers, and the first feature types: ores, disks, springs, lakes and single blocks. Code: `crates/mako-integrated-server/src/v774/worldgen/decorate/`. The code has no comments, so the sources and measurements are here.

The engine is not used by the game yet. The caller must give it finished chunks (terrain, surface, carvers).

## Add a feature type

1. Make a new file in `decorate/`, for example `tree.rs`.
2. Write `pub fn build(value: &Value, builder: &mut Builder<'_>) -> Result<Box<dyn Feature>, String>`. `value` is the `config` object from the data file. Read every field here, so that `place` has no parsing.
3. Implement `Feature` for your struct: `fn place(&self, cx: &mut Context<'_>, at: Pos) -> bool`. The result says whether something was placed.
4. Add one line to the `match` in `feature_type` in `decorate/mod.rs`.

What a feature can use:

| Need | Use |
| --- | --- |
| Read a block, a height, a biome | `cx.level.state(at)`, `cx.level.surface(kind, x, z)`, `cx.level.biome(at)` |
| Write a block | `cx.set(at, state)`. Only ores use `cx.set_below_heightmaps`. Writes outside the 3x3 chunks around the decorated chunk are dropped |
| Random numbers | `cx.random`. The seed is already set. The order of the draws matters |
| A block state from data | `builder.blocks.parse(json)` when building, never in `place` |
| A changed property | `builder.blocks.with(state, key, value)` when building |
| A block tag or list | `builder.blocks.set_of(json)`, `builder.blocks.tag(name)` |
| A nested feature | `builder.placed(json)` or `builder.configured(json)` when building, then `cx.place(id, at)` or `cx.place_configured(id, at)` |
| Numbers, predicates, state providers | `IntProvider`, `HeightProvider`, `Predicate`, `RuleTest`, `StateProvider`. Add missing kinds there, not in the feature |

A type that is not known does not stop the world. `Decorator::unsupported()` lists it with the reason, its place in the order stays, and only that feature is missing.

## How it was measured

`tools/worldgen-oracle/decoration.py` runs the real server with a data pack for each question and reads the region files. `crates/mako-difftest/tests/worldgen_features_1211.rs` makes the same chunks with our code and compares every block. The workflow `worldgen-features.yml` does both. No server output is committed.

| Stage | World | Question |
| --- | --- | --- |
| PF | Flat stone, 30 marker features | Placement modifiers, number and height providers |
| OR | Flat stone | Ore and disk shapes at fixed places |
| OS | Vanilla shape | Ores at the surface |
| LK | Flat stone | Lakes |
| HM | Flat stone with loose blobs above | Which heightmaps follow new blocks |
| SP | Vanilla shape | Springs |
| IX | Dense vanilla biomes, one marker for each placed feature | The order index of every feature |
| RF | Vanilla shape, biomes and lists. Only supported types place blocks | Everything together |

Vanilla decorates neighbouring chunks in an order that depends on its threads: two runs of the real server with one seed differ where features of two chunks touch. The test decorates in two opposite orders. A block that matches in one of them is counted as "depends on the chunk order" and not as wrong. The count is printed.

## Rules

"Measured" names the stage. "cubiomes" is commit `e61f905`.

| Rule | Source |
| --- | --- |
| Feature random: xoroshiro128++ with Java-style bounded draws | cubiomes `rng.h`, measured PF |
| Decoration seed of a chunk, plus index, plus 10000 for each step | cubiomes `finders.c`, measured PF and IX |
| Gaussian numbers: polar method | Java SE documentation of `Random.nextGaussian`, measured PF |
| Order: a depth-first sort of (step, first appearance) with edges between neighbours in each biome list. Biomes come in the order of the biome parameter report | Own hypothesis, measured IX (all indices) |
| Repeats run depth-first: one copy goes through all later modifiers and the feature before the next copy starts | Measured PF |
| Draw order of `in_square`, `random_offset`, `rarity_filter`, and every number and height provider in `number.rs` | Fields from the wiki, draws measured PF |
| `environment_scan` reaches `max_steps` blocks. `surface_relative_threshold_filter` includes both ends | Measured PF |
| Noise counts use one 2D simplex noise with the fixed seed 2345 for all worlds | Formula from the wiki, noise from cubiomes `noise.c`, seed found by search over PF output |
| `WORLD_SURFACE_WG` and `OCEAN_FLOOR_WG` stay as the terrain left them. The other four follow new blocks | Measured HM |
| Ore: a line of spheres, spheres inside other spheres removed, sine table for the radius, exact sine for the direction | Own fit, measured OR for sizes 3 to 64 |
| Ore blocks do not update any heightmap, so later features still see the old surface | Measured HM |
| Ore: starts only if the ocean floor is high enough somewhere under its box | Hint in the wiki, limits measured OS |
| Ore: the direction and both heights are drawn before that check | Measured OS |
| Ore: one draw for each matching block when the discard chance is between 0 and 1 | Measured OR |
| Scattered ore: distance grows with the attempt number, up to 7 | Measured OR |
| Disk: full circle, from the top layer down, one draw for the radius | Measured OR |
| Lake: 4 to 7 ellipsoids in a 16x8x16 box, lower half fluid, upper half `cave_air`, then the border | Measured LK |
| Spring: valid block above, counts of valid and empty blocks on the four sides and below | Fields from the wiki, measured SP |

Not measured, written from the field descriptions only: `fixed_placement`, `environment_scan` upwards, `allowed_search_condition`, lakes next to other liquids. `count_on_every_layer`, the `random` rule tests and the Nether and End are not supported.

## Sources

Minecraft Wiki (CC BY-NC-SA 3.0, facts only, own words), the last revision before 26.1:

| Page | Revision |
| --- | --- |
| Placed feature | 3447769 |
| Configured feature | 3425411 |
| Ore (feature) | 3301709 |
| Disk | 3427149 |
| Lava Lake | 3337463 |
| Spring | 3475556 |
| Feature | 3315261 |
| Block predicate | 3427779 |
| Block state provider | 3339436 |
| Simple Block | 3186449 |

Newer revisions of these pages were opened first, by mistake (Placed feature 3948718, Configured feature 3964657, Disk 3964295, Ore (feature) 3953008, Lava Lake 3964286, Spring 3964530, Feature 3964915, Block predicate 3934456, Block state provider 3950146, Simple block 3949948, Freeze top layer 3818598, Number provider 3962716). The field names were then looked up in the old texts. Two things have no older page: the number provider kinds (the old "Number provider" page only redirects to "Loot table") and the `if_true`/`then` fields of state provider rules. Their names are also in the game's data files, and their behaviour is measured in PF, OR and RF, so nothing depends on the newer text alone.

cubiomes is MIT, see `THIRD_PARTY_NOTICES.md`. Field names and values are read at run time from the player's own jar.
