# 1.21.11 worldgen: aquifers and ore veins, measured rules

Status: rules measured, no Rust generator code yet. Stage outline: `2026-12-30-worldgen-stages.md` on branch `docs/worldgen-stages`.

Probe stages are in `tools/worldgen-oracle/aquifer_stages.py`, the fits in `tools/worldgen-oracle/aquifer_fit.py`. Both run in CI through `worldgen-oracle.yml` (`fit_run` takes the id of a run with golden artifacts, `fit_checks` the checks). Artifacts live for 7 days. Seeds were 0 and `mako`. The vein, grid and barrier numbers below came from earlier versions of the fit scripts run by hand on the same artifacts; only the check `ties` has been started in CI.

## Ore veins (run 52796207640)

Random: the world's positional random, seeded by the name `minecraft:ore`, forked, then XOR of its low half with the block position number (`position_seed` in `mako-world-v774`). Draws are floats u1, u2, u3.

- Toggle above 0 is copper, Y 0 to 50; otherwise iron, Y -60 to -8.
- With d the distance to the nearer Y limit, the block is in a vein when `abs(toggle) - 0.2 + 0.2 * clamp(d / 20, 0, 1) >= 0.4`.
- u1 above 0.7 leaves the block alone. So 70 % change, not 30 % as the wiki says.
- Ore when u2 is below a chance that rises from 0.1 to 0.3 while `abs(toggle)` goes from 0.4 to 0.6, and gap is above -0.3. Otherwise granite or tuff.
- Ore with u3 below 0.02 is a raw metal block.

VN_RICH: 0 wrong of 682,496 sampled blocks for each seed. Ridged was held at -1. The cut at ridged 0 is from the wiki; stages VN_ALL and S2 have data but were not compared.

## Aquifer centres (runs 52794359882, 52796932150)

- One centre per 16 x 12 x 16 cell, at the cell corner plus `nextInt(10)`, `nextInt(9)`, `nextInt(10)` (x, y, z). Random as above, named `minecraft:aquifer`, with cell numbers as the position. A block uses its nearest centre.
- Floodedness is read at the centre's block position. Above 0.8: sea level fluid. Above 0.4: local level. Otherwise air.
- A flooded centre at Y -55 or lower acts as the lava floor, so blocks above it are air. This is read from mismatches and not yet confirmed.
- Local level: `cy * 40 + 20 + 3 * floor(spread * 10 / 3)`, spread read at cell numbers (x / 16, cy = y / 40, z / 16). Seen on several hundred centres per seed.
- Lava where `abs(lava) > 0.3`, read at cell numbers (x / 64, y / 40, z / 64), for local levels under Y -10 (limit from the wiki).

About 2 % of sampled blocks in AQ_GRID still differ. Many lie next to a border between wet and dry centres, where fluid had moved before the chunk was saved.

## Barriers (AQ_BAR0, AQ_BARN, run 52796932150)

D1 <= D2 <= D3 are squared distances to the nearest centres, L their levels, `s(i, j) = 1 - (Dj - Di) / 25`.

For a pair with different levels: `g = abs(Li - Lj)`, `m = y + 0.5 - (Li + Lj) / 2`, `e = g / 2 - abs(m)`.

- m above 0: `v = e / 1.5` if e is above 0, else `e / 2.5`.
- otherwise: `v = (e + 3) / 3` if that is above 0, else `(e + 3) / 10`.
- `p = 2 * (v + barrier)` when v is within -2 to 2, else `2 * v`. Equal levels give 0.

The block is stone when `density + s12 * max(p12, s13 * p13, s23 * p23) > 0`. Terms with s at or below 0 are dropped.

521 wrong of 4,099,978 blocks without lava centres. The ones looked at were ties between the third and fourth distance.

## Open

1. Tie order and the exact set of cells searched (check `ties`).
2. The preliminary surface: which samples count, the 64-block ramp, and the cap on the local level (check `surface`, stages AQ_SURF, AQ_SURFL).
3. Deep dark limits (check `dark`, stage AQ_DARK).
4. Lava next to water, and the lava floor near Y -54.
5. Rust: `aquifer.rs` and `ore_vein.rs` behind one call from `chunk.rs`, then stages S1 and S2 in `worldgen_1211.rs` with their own ratchet lines.

Run 52829940154 was started to make chunks saved before their fluids move. Its first version found none ready (run 52799014713), so check that this one works.

## Sources

- Minecraft Wiki: Noise router (3347200), World generation (3359156), Ore vein (3381050), Noise settings (3315421), Density function (3378123).
- Router entries in the player's own 1.21.11 jar. Noise and random code already in this repo (cubiomes, MIT).
- `position_seed` in `mako-world-v774` was checked against the real client, but that file names no source for the formula.
- To review: a download of the wiki title "Aquifer" redirected to the page source of "Cave" (3380911). Only lines matching aquifer, flood, barrier or vein were shown, and the copy was deleted. No rule above is based on it.
- To review: the candidate names, ranges and formula shapes tried in the fits were proposed by an AI model, which may know game code from training. They were kept only because they matched the game's output.
