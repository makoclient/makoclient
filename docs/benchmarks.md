# Benchmarks

Dated 2026-11-10. Tool: `crates/mako-bench` (a separate binary, not a client `--bench` mode: it needs no menu, network, Minecraft install or input code, so it cannot be disturbed by them).

```
cargo build --release -p mako-bench
target/release/mako-bench [--cpu-only] [--frames N] [--radius R] [--size WxH] [--vsync] [--low-latency] [--no-multi-draw]
```

`--low-latency` turns on the client's Low Latency Mode (`Renderer::set_low_latency(true)`) for the GPU part. Off by default, as in the client. The JSON and the table print `low_latency` next to `vsync`, so runs with and without the flag can be told apart.

It prints a human table to stderr and one JSON line to stdout.

## What it does

- Builds a deterministic terrain (integer-hash value noise, no assets): hills, sea, sand, trees, tall grass, flowers. Default radius 12 = 625 columns, 2951 sections.
- CPU part (no window, no GPU): meshing of all sections on one thread and on all threads, chunk-column decode throughput (`mako-protocol`), median of 5 repeats.
- GPU part: opens a window (vsync off), uses the checker atlas, flies a fixed circular camera path of 120 warm-up + 3000 frames (frame-indexed, so the path does not depend on timing). Reports average FPS, 1 % and 0.1 % lows, startup to first frame, peak RSS, draw calls.
- "1 % low" = 1000 / mean of the slowest 1 % of frame times (0.1 % likewise). Startup = process start (including terrain generation) to the first presented frame.

## What the scene does NOT include yet

Entity models, players, particles, sky/clouds/sun, real Minecraft textures (checker atlas), lighting, HUD/UI/text, block entities, chunk loading during play, the network and game logic. Do not compare these numbers with other clients yet.

## Machine

Fedora 44, AMD Ryzen 5 PRO 5650U (6C/12T), Radeon Vega (Renoir iGPU, RADV, Mesa 26.2.6, Vulkan), 14 GB RAM, Wayland session, window 1280x720 (compositor kept it; 1920x1015 in the 1080p runs), on AC power, `balanced` tuned profile. The GPU clock is dynamic, so run-to-run noise is about 5 % and the machine drifts by up to 15 % over minutes (thermal / DVFS). Gains below 5 % cannot be proven here.
Measurements were taken only while no game-client trace recording was running. Base commit for the baseline: `4054ed0` (bench added on top of `c1b65be`).

## Baseline (3 runs, 1280x720, release, commit 4054ed0)

| metric | run 1 | run 2 | run 3 | median |
| --- | --- | --- | --- | --- |
| average FPS | 669 | 684 | 676 | 676 |
| 1 % low FPS | 154 | 176 | 158 | 158 |
| 0.1 % low FPS | 66 | 145 | 63 | 66 |
| avg frame ms | 1.49 | 1.46 | 1.48 | 1.48 |
| max frame ms | 32.7 | 7.6 | 34.7 | 32.7 |
| startup to first frame ms | 434 (cold shader cache) | 240 | 238 | 240 |
| peak RSS MB | 218 | 238 | 236 | 236 |
| meshing, 1 thread, 2951 sections (ms) | 125.9 | 128.7 | 126.4 | 126.4 (42.8 us/section) |
| meshing, 12 threads (ms) | 27.3 | 28.5 | 33.7 | 28.5 |
| chunk decode, 625 columns (ms) | 5.2 | 5.3 | 5.3 | 5.3 (6.9 GB/s) |

Per frame: 747 draw calls, 507 visible sections, 221k quads. In the client path (parallel mesh + upload): 39 ms meshing, 13 ms upload, 140 ms GPU init.

Other sizes (single runs): 320x180 gives 1190 FPS average; 1920x1015 gives 409 FPS.

## Where the frame time goes (1280x720)

Temporary timers inside `Renderer::render` (not committed), per frame: waiting for the swapchain image 0.94 ms, `queue.submit` 0.40 ms, present 0.13 ms, world prepare 0.08 ms, command recording 0.04 ms. The frame is GPU-bound. Replacing the opaque fragment shader with a constant colour gave only about 5 % (610 vs 580 FPS), so texturing is not the limit. Moving all vertices off-screen (vertex shader still runs) raised 596 to 882 FPS, so rasterisation of the geometry is the largest controllable part, vertex work and driver/compositor overhead the floor.

## Optimizations

### Kept

1. Mesher: compact neighbour-flag table. The face-culling check read the 52-byte `StateRender` of every neighbour from a 65 536-entry table (cache misses). A 4-byte flag table (occludes + group) is used instead. Mesh output is unchanged (all mesher tests, including the serial/parallel equality test, pass).

| metric (interleaved A/B, 7 runs each, median) | before | after |
| --- | --- | --- |
| meshing, 1 thread (ms) | 125.4 | 102.6 (-18 %) |
| meshing, 12 threads (ms) | 26.3 | 22.0 (-16 %) |

Full interleaved run (3 runs each, 1280x720, median; the machine was slower than during the baseline series, so compare only within this table):

| metric | before | after |
| --- | --- | --- |
| average FPS | 608 | 613 (same, GPU-bound) |
| meshing, 1 thread (ms) | 133.5 | 110.7 (-17 %) |
| meshing, 12 threads (ms) | 43.3 | 34.7 (-20 %) |
| in-client mesh at startup (ms) | 47.0 | 33.9 |
| startup to first frame (ms) | 248 | 227 |

Rendering FPS is not changed by this commit; it speeds up meshing (chunk loading, block updates).

### Tried and dropped

- Skip the overlay texture fetch in the fragment shader when there is no overlay: 628 vs 610 FPS (noise), dropped.
- One multi-draw-indirect call per pass instead of 747 draws (needs `INDIRECT_FIRST_INSTANCE`; pixel-identical in an offscreen test): 1280x720 787 vs 765 FPS, 320x180 1454 vs 1434 FPS. No gain on this machine, dropped. It may help on a faster GPU or a slower CPU; retest there.

## Round 2 (branch perf/render-2)

All round 2 numbers are interleaved A/B runs (A,B,A,B,...), 1280x720, medians; base = origin/main `2372023`. The machine drifts, so absolute FPS differs between series.

### Kept: per-direction culling of section faces

Opaque and translucent pipelines already use GPU back-face culling (`cull_mode: Back`); the cutout pipeline has none (leaves and plants can be seen from behind through holes) and is drawn whole. The mesher now sorts the quads of each pass by direction (`face_counts`), and `WorldRenderer::prepare` computes, from the camera passed to the renderer (never from the player), which of the six directions can face the camera for each section (`visibility::facing_mask`: a +Y face of a section is only front-facing when the eye is above the section's lowest plane, and so on per axis). Only runs of visible directions are drawn; neighbouring visible directions are merged into one draw call. Test: for 200 eyes plus edge cases, every quad that is front-facing for the eye is inside a drawn range.

| metric (8 interleaved pairs, median) | before | after |
| --- | --- | --- |
| average FPS | 543 | 643 (+18 %) |
| quads submitted per frame | 221127 | 130738 (-41 %) |
| draw calls per frame | 747 | 794 |

### Kept: section visibility (frustum check verified, cave-style occlusion added)

Frustum culling of sections was already done per section with a tight AABB test against the six planes (`Frustum::intersects_aabb`); nothing to add there. New: at mesh time each section gets a 6x6 face connectivity (flood fill over non-occluding cells, `occlusion::Connectivity`; solid sections with empty meshes keep their entry, so they still block; only `remove_section`, used when a chunk unloads, forgets it). At draw time `Occlusion::flood` starts at the section of the render camera and walks neighbours that are inside the frustum, only through connected face pairs and only along monotone paths (never stepping back towards the start section, which a straight view ray never does). Unknown or not yet meshed sections count as open, so nothing is hidden wrongly. Fallback to frustum-only for the frame: camera section solid, camera outside the known section bounds (plus world height), or `Renderer::set_occlusion_culling(false)`. Tests: wall, gap, tunnel, frustum limit, camera inside solid, camera outside the world, camera far from any player.

New bench option `--scene hills|caves` (default hills) and `--no-occlusion`. The `caves` scene is solid rock to y=100 with noise tunnels and a ring tunnel at y=41 that the camera flies along (4368 sections, 1.55 M quads).

| scene (interleaved pairs, median; machine quiet, load below 1.5 at the start) | occlusion off | occlusion on |
| --- | --- | --- |
| caves, 5 pairs: average FPS | 990 | 1217 (pairs +26 %, +35 %, +22 %, +16 %, +19 %; median +23 %) |
| caves: draw calls / quads per frame | 1889 / 165705 | 919 / 83204 |
| caves: sections drawn per frame | 1016 | 460 |
| hills, 4 quiet pairs: average FPS | 831 | 833 (same within noise) |
| hills: draw calls / quads per frame | 793 / 130308 | 793 / 130308 (221 sections hidden, they hold no front-facing quads) |

Per-frame cost on open terrain. The first version flooded from the camera section every frame through hash maps and tested the frustum per visited section; on the open hills scene that made occlusion on 7 % slower than off (666 vs 720 FPS, 5 pairs). Now the flood does not depend on the view direction, so its result is cached per camera section and per change of the occlusion graph (a section was meshed with different connectivity, unloaded, or the known bounds grew), and the visited set is a dense array indexed relative to the known section bounds instead of a hash map. The per-section frustum test stays in `prepare`, so a cache hit costs one array lookup per resident section. Tests cover the invalidation (camera section, graph change, bounds growth, clear) and that a cached result equals a fresh flood. The dense array covers only the camera section plus or minus 40 sections on each axis (the largest view distance a 1.8.9 server can send is 32 chunks, plus a margin) intersected with the known bounds, so at most 81^3 = 531441 cells whatever the bounds are (the bounds only grow, so far teleports or far arenas in one world used to make them huge); sections outside that box count as not reached, the cell indices stay far below `u32::MAX`, and all coordinate arithmetic saturates. Tests: two sections 100,000 apart give a small box and the neighbours are still reached, a camera far from an old area gives the same result as a world that never had the old area, and sections at `i32::MAX` / `i32::MIN` do not overflow. Re-check after the clipping, 3 interleaved pairs each (the load was 0.6 at the start, only another agent's idle Gradle daemon was running): hills on vs off 865 vs 813 FPS, caves 1330 vs 995 FPS (+34 %), drawn quads and draw calls unchanged (hills 130308 / 793, caves 83204 / 919). Because the flood is no longer limited to the frustum it can reach a few more sections than before (caves: 460 instead of 428 drawn, 83204 instead of 79467 quads). Result: hills on vs off 833 vs 831 FPS in the 4 quiet pairs (pairs 5 and 6 of that series ran while the machine got busy and are left out: 701/677 and 625/659 FPS), caves keep a +23 % gain.

Bug fix after review: the first version of this commit dropped the occlusion entry of a section whose mesh was empty (a fully solid buried section), because the empty-mesh path went through `remove_section`, so such sections were treated as open. Fixed (the entry is now only forgotten on a real unload; two tests with a no-op GPU backend cover it and fail on the old code). Measured right after the fix (before the flood rewrite described above): caves 765 -> 982 FPS (median +28 %), hills 720 -> 666 FPS. Before the fix the series gave caves 663 -> 756 FPS (428 -> 429 sections drawn, 79467 vs 79535 quads), hills 782 -> 753. The fix changed the drawn sections and quads by under 0.1 % in these two scenes, because the buried solid sections there are surrounded by surfaces that are reached anyway; the FPS difference between the series is machine drift.

Cost: meshing gets slower because of the flood fill: 1 thread, 2951 sections, interleaved runs: 108.5 -> 135.7 ms in the first pair, +21 % to +25 % in four of five pairs (the machine got loaded later in the series); 12 threads about 24 ms -> 31 ms. Kept because the occlusion gain in enclosed terrain is large and meshing is off the render path, but this is the thing to optimise if chunk loading becomes a bottleneck. The bench hills scene has almost no occlusion gain.

### Kept: budgeted remeshing (`MeshQueue`) for frame-time lows

Frame-time trace (bench now reports `slowest_frames` as [frame index, ms]): in a static scene on a quiet machine the slowest frames are 5-6 ms, spread randomly with no periodic or startup spikes (0.1 % low 164 FPS). Runs with spikes of 30-300 ms in clusters (for example frames 1121-1313 every third frame) coincided with other builds on the machine, so those lows are interference, not the renderer. The real client has a code path that can cause spikes: chunk and block updates were meshed and uploaded synchronously on the main thread (`remesh` in `app.rs`), so a burst of loaded chunks stalls a frame. Meshing already uses all threads (rayon); buffers are sub-allocated from shared 4M-vertex pages, so there is no buffer creation per section.

Fix: `mako_render::MeshQueue`. Dirty sections are queued (deduplicated), each frame the nearest 96 to the render camera are taken and meshed in batches of 8 until a 2 ms budget is used, the rest stay queued. The client uses it for network chunk updates; the initial world load and block-break remeshing stay immediate. New bench option `--stream sync|queued`: every 150 frames 500 sections are re-meshed and re-uploaded (a chunk burst), either all at once or through the queue.

| metric (4 interleaved pairs, hills, median; the machine was noisy) | sync | queued |
| --- | --- | --- |
| average FPS | 465 | 515 |
| 1 % low FPS | 59 | 121 |
| 0.1 % low FPS | 40 | 51 |

The 0.1 % low and the max frame time stay dominated by outside noise in this environment (even without streaming the max frame was 35-47 ms in two runs), so only the 1 % low improvement is claimed. Cost: a burst of sections appears over several frames instead of one stall.

### Not changed: vertex format, arena, front-to-back order

The vertex is already 8 bytes (position 3x9 bits, corner, face, tile, overlay tile and tint packed in two `u32`, per-section origin from a storage buffer), below the 8-12 byte target, so there is nothing to pack further. Section meshes are already sub-allocated from shared 4M-vertex pages with a free list (no buffer pair per section), and visible sections are already sorted by distance: opaque and cutout are drawn near to far, translucent far to near. Nothing to measure, nothing changed.

### CPU side (measure only, no optimisation)

`mako-bench` now also times the public `mako-physics` API read-only (median of 3 runs, release): a sprinting, periodically jumping player on the bench terrain runs at about 1.55 M ticks/s (0.64 us per tick, `Player::tick`); `pick` with 100 target boxes around the eye runs at about 0.61 M calls/s (1.64 us per call). The tick rate of the game is 20 per second, so both are far below any frame budget.

### Round 2 summary (hills scene, 5 interleaved pairs, base `2372023` vs final, medians)

| metric | base | final |
| --- | --- | --- |
| average FPS | 565 | 616 |
| 1 % low FPS | 140 | 143 |
| 0.1 % low FPS | 51 | 58 |
| draw calls per frame | 747 | 792 |
| quads submitted per frame | 221127 | 130623 |
| peak RSS (MB) | 234 | 237 |
| meshing, 1 thread, 2951 sections (ms) | 106.8 | 133.8 (occlusion flood fill) |

The lows in this series are dominated by outside load on the machine; trust the quads, draw calls and the per-feature tables above more than the lows.

## Not measured

Windows, X11 (only Wayland), NVIDIA / Intel GPUs, a weak integrated-graphics PC, input lag, the other clients (vanilla, Sodium, Lunar, ...).

## Biggest remaining cost

GPU-side geometry is still the largest cost: about 130k quads per frame on the hills scene after direction culling (down from 221k). The cutout pass (leaves, plants, glass-like blocks) has no back-face culling and is drawn in all directions, so it is the next candidate, but culling it changes what is visible through leaf holes. The second cost is on the CPU: meshing got about 25 % slower from the occlusion flood fill (a few dozen microseconds per section), which matters when many chunks load at once; the per-frame flood also costs the hills scene a few percent where it hides nothing.

## Mako vs vanilla 1.8.9

Measured on 2026-11-11 on the same laptop (Ryzen 5 PRO 5650U, Radeon Vega iGPU, Fedora 44, Mesa 26.2.6, GNOME on Wayland, on AC power, `balanced` profile). Command: `tools/bench-vanilla.sh` (see its header; `tools/bench-vanilla-stats.py summary <results.jsonl>` prints the table). Raw frame logs stay in `.local/bench-vanilla/` and are not committed.

### Method

- One benchmark server for both clients: `mako-bench serve --scene hills|caves --view N` (offline mode, protocol 47, own code, no vanilla server jar). It sends the bench terrain as chunk data (the square of `2N+1` chunks around the spawn), keeps the time at noon, sends keep-alives, puts the player at a fixed spot (hills: on the grass at 8.5, 68, 8.5; caves: inside the ring tunnel) and sends a position-and-look packet every tick with the same yaw sweep (360 degrees in 600 ticks, pitch 5 degrees down). Both clients join as creative players, so both see the same world and the same camera path.
- Vanilla: the real 1.8.9 client started through the Loom run configuration of `tools/oracle-189` (Fabric loader 0.18.3, Legacy Yarn names, Java 25.0.4.1 OpenJDK 64-Bit Server VM with default flags, started with `--width 1280 --height 720`). The oracle mod got a bench mode (`Bench.java`): it hides the HUD through the public option field and records the time between consecutive game-loop iterations. Vanilla options are written to `run/options.txt` before each run. `useNativeTransport:false` is needed because Netty's epoll transport of 1.8.9 does not work on Java 25.
- Ours: release build of `mako-client` with the dev-only cargo feature `frame-log` (not in normal builds). The Max Framerate option is ignored while the frame log runs, so the run is never capped. Started with `--no-vsync`, it records the time between consecutive presented frames, skips the HUD and writes frame times, CPU time and peak RSS to a file. Textures come from the same 1.8.9 client jar (`MAKO_MINECRAFT_DIR` pointing to a symlink in `.local/`), as vanilla.
- Timers: MangoHud was tried first (it loads into the Java GL process with `mangohud --dlsym`) but produced no log and no control socket for the Java client here, so both sides use in-process timers. Frame time = interval between consecutive frames in the game loop (vanilla) or between consecutive presented frames (ours).
- Warm-up 20 s, then 30 s measured. For ours the warm-up starts when all chunks have arrived and the mesh queue is empty; for vanilla when the player has entered the world (the chunks arrive in the same burst and vanilla builds its chunk meshes in the background during the warm-up).
- Display: both through X11 (XWayland; ours with `WAYLAND_DISPLAY` unset, vanilla's LWJGL2 is X11 only). One extra line for ours on Wayland. The whole run was started with `gnome-session-inhibit --inhibit idle` so the screen did not blank; no system or GNOME setting was changed. FPS above 1000 shows that XWayland did not cap the frame rate.
- Quiet machine: every run started with a 1-minute load average below 1.5 and no cargo, rustc, gradle, java or compiler process using CPU other than the started game (the script checks this and logs it in `results.jsonl`; the number of runs that started quiet is in the table). Runs alternate vanilla, ours, vanilla, ours (3 pairs per setting). The load average rises while our own runs go, so values just under 1.5 at the start are caused by the previous run.
- Hardware rendering: vanilla reports `AMD Radeon Graphics (radeonsi, renoir, ACO, DRM 3.64, 7.2.15-200.fc44.x86_64)`, OpenGL 4.6 Compatibility Profile Mesa 26.2.6. Ours reports the wgpu adapter `AMD Radeon Graphics (RADV RENOIR)`, Vulkan, IntegratedGpu, driver radv Mesa 26.2.6. Neither uses software rendering.

### Settings

| setting | vanilla 1.8.9 | Mako Client |
| --- | --- | --- |
| window | 1280x720 (`--width/--height`) | 1280x720 |
| vsync | off (`enableVsync:false`) | off (`--no-vsync`, present mode AutoNoVsync) |
| frame cap | Max Framerate unlimited (`maxFps:260`) | none |
| render distance | 8 and 12 chunks | the server sends a square of 8 or 12 chunks; we render the loaded chunks within the Render Distance option (default 12) |
| graphics | Fancy (`fancyGraphics:true`) | cutout leaves (all faces, like Fancy) |
| smooth lighting | off (`ao:0`) | none (flat shade per face) |
| clouds | off | not rendered |
| VBOs | on (`useVbo:true`) | n/a (own vertex buffers) |
| particles | minimal (`particles:2`) | not rendered |
| HUD | hidden | not drawn |
| FBO | on | n/a |
| extra vanilla run | default video settings (vsync on, Max Framerate 120, smooth lighting max, clouds on, VBOs off, particles all) with the same server, render distance 12 | |

### Results (median of 3 runs per row)

| scene | view | client | display | runs | quiet start | avg FPS | 1 % low | 0.1 % low | median ms | p99 ms | CPU % of one core | RSS MB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| caves | 8 | ours | x11 | 3 | 3/3 | 1443 | 625 | 482 | 0.65 | 1.45 | 92 | 207 |
| caves | 8 | vanilla | x11 | 3 | 3/3 | 689 | 199 | 140 | 1.26 | 3.87 | 119 | 874 |
| hills | 8 | ours | wayland | 3 | 2/3 | 1066 | 176 | 104 | 0.75 | 4.93 | 65 | 213 |
| hills | 8 | ours | x11 | 3 | 3/3 | 1051 | 483 | 371 | 0.93 | 1.90 | 75 | 203 |
| hills | 8 | vanilla | x11 | 3 | 3/3 | 457 | 139 | 105 | 1.93 | 5.77 | 129 | 805 |
| hills | 12 | ours | wayland | 3 | 3/3 | 865 | 163 | 92 | 0.91 | 5.21 | 66 | 241 |
| hills | 12 | ours | x11 | 3 | 3/3 | 838 | 433 | 336 | 1.17 | 2.12 | 73 | 233 |
| hills | 12 | vanilla | x11 | 3 | 3/3 | 376 | 121 | 96 | 2.31 | 6.75 | 144 | 899 |
| hills | 12 | vanilla-default | x11 | 3 | 3/3 | 60 | 43 | 25 | 16.65 | 17.65 | 33 | 806 |

Reading it: on the hills scene Mako Client averages about 2.3x the FPS of vanilla at render distance 8 (1051 vs 457) and 2.2x at 12 (838 vs 376), with 3.5x better 1 % lows (483 vs 139 and 433 vs 121), 0.5-0.6 of the CPU time and a quarter of the memory (203 vs 805 MB; vanilla's figure is the JVM with its default heap). On the caves scene (enclosed tunnels, where our occlusion culling helps) the ratio is 2.1x (1443 vs 689). With vanilla's default video settings (vsync on) it runs at 60 FPS. On Wayland natively our average was the same as through XWayland, but the lows were much worse (1 % low about 170 FPS, p99 about 5 ms). The cause is the Mailbox present mode that GNOME's compositor forces with vsync off, and it is fixed since: see [Native Wayland frame-time lows](#native-wayland-frame-time-lows-2026-11-11). The Wayland rows of the table above are from before the fix; use the X11 rows for the comparison with vanilla.

### Caveats

- Mako Client does less work per frame than vanilla. Not drawn by us: sky gradient, sun and moon, stars, fog, clouds (also off in vanilla here), entities and their shadows, particles, block entities, the held item (not checked whether vanilla hides it with the HUD), weather, biome colours (we use fixed tints, the server sends biome 1 for every column) and real lighting (the server sends full sky light for every block, so both show flat light). Part of the gap is therefore not a like-for-like win; the number to quote is "world geometry plus shading, same scene, same camera".
- The vanilla client runs under Fabric Loader with Mixin (one injection at the head of the game loop and one at tick) and the Loom dev environment, on Java 25 instead of the usual Java 8, with default JVM flags. The per-frame cost of the mod is a timestamp and a list append; the JVM choice can move vanilla's numbers either way.
- Frame time is measured inside each process, with slightly different definitions (see Method). The two runs differ in when the warm-up starts.
- The terrain is the synthetic bench terrain (hills, sea, trees, plants), not a real map; the player stands on the ground and sweeps the camera in a circle. A PvP map with entities, players and effects will have different numbers.
- Our render distance is the amount of data the server sends; vanilla's own chunk selection and culling (shape of the loaded area, frustum, occlusion) may draw a slightly different set of chunks. The Wayland rows are one setup on one compositor.
- Not measured: Windows, NVIDIA/Intel, other vanilla Java versions, Lunar (the checklist row stays partly done until a Lunar run exists).

## Native Wayland frame-time lows (2026-11-11)

In the comparison with vanilla (above) the native Wayland rows had the same average FPS as XWayland (hills, view 8: 1066 vs 1051) but a 1 % low of 176 instead of 483 FPS and a p99 frame time of 4.93 instead of 1.90 ms. This section finds the cause, fixes it and measures before and after. The fix is in `crates/mako-render/src/pacing.rs` and `gpu.rs`; X11, Windows and vsync on are unchanged.

Machine and setup as above (Ryzen 5 PRO 5650U, Radeon Vega iGPU with RADV, Mesa 26.2.6, kernel 7.2.15, GNOME Shell and Mutter 50.6, wgpu 30.0.1, winit 0.30.13, AC power, `balanced`, window 1280x720). The laptop was rebooted between the first diagnosis runs and the sweep and the final series, with fewer applications open afterwards, so Mutter's own load and the absolute numbers differ between the tables below.

### Cause

Short version: with vsync off, native Wayland can only use the Mailbox present mode on this compositor, and every presented frame is one buffer commit to Mutter. At about 1000 FPS about once per display refresh the compositor does not hand a buffer back for 3-5 ms and the client waits inside `vkAcquireNextImageKHR`. More swapchain images do not help; presenting fewer frames does.

1. **Present mode.** wgpu `AutoNoVsync` tries Immediate, then Mailbox, then Fifo. The surface offers (the client logs this now): through XWayland `Immediate, Mailbox, Fifo, FifoRelaxed` (from `vulkaninfo`), on native Wayland `Mailbox, Fifo`. Mesa's Wayland WSI only offers Immediate when the compositor has `wp_tearing_control_v1`; `wayland-info` shows that Mutter 50.6 does not (it has `wp_fifo_v1`, `wp_commit_timing_v1`, `wp_presentation` and explicit sync). So X11 runs Immediate and Wayland runs Mailbox. The frame latency was the wgpu default 2; for Mailbox Mesa creates `max(4, latency + 1)` images (counted as `zwp_linux_buffer_params_v1.create_immed` requests with `WAYLAND_DEBUG=client`: 4, 4, 4, 6, 9 images for latency 1, 2, 3, 5, 8).
2. **Where the slow frames are.** Temporary timers (not committed) around `get_current_texture`, prepare, encode, `submit` and `present` in `Renderer::render`. On native Wayland almost every frame of 3 ms or more is slow inside `get_current_texture`, and the stalls come once per refresh. First diagnosis run, before the reboot: 1775 of 28870 frames (6.2 %) were 3 ms or longer, 1773 of them in acquire, median 4.97 ms; the time between two stalls had a median of 16.66 ms (p10 16.07, p90 17.27), the refresh period of the 60.049 Hz panel. After the reboot the same picture with shorter stalls (sweep below: 2.8 % of the frames, mean 3.5 ms). A patched copy of wgpu-hal (not committed) split the call in the first run: wgpu's own wait for the GPU averaged 0.007 ms (p99.9 0.06 ms), and all 1240 calls of 3 ms or more were in `vkAcquireNextImageKHR` (mean 4.25 ms). So the GPU keeps up; the driver waits for the compositor to give a buffer back. The time between the end of one frame and the start of the next (winit event loop) is 0.03 ms, the same as on X11.
3. **Not the swapchain size.** Single 15 s runs (8 s warm-up) after the reboot, quiet machine, on a prototype build with environment switches for the frame latency and for the minimum time between two presents (2 frames in flight in the paced runs):

   | condition (hills, view 8) | avg FPS | 1 % low | p99 ms | frames ≥ 3 ms | acquire p99 ms |
   | --- | --- | --- | --- | --- | --- |
   | Wayland, latency 2 (default, 4 images) | 1017 | 241 | 3.45 | 2.83 % | 2.89 |
   | Wayland, latency 5 (6 images) | 959 | 224 | 3.61 | 4.11 % | 2.82 |
   | Wayland, latency 8 (9 images) | 880 | 218 | 3.67 | 4.68 % | 2.93 |
   | Wayland, latency 12 (13 images) | 947 | 207 | 3.84 | 4.79 % | 2.95 |
   | Wayland, presents at least 1 ms apart | 1060 | 313 | 2.59 | 0.10 % | 0.13 |
   | Wayland, at least 2 ms apart | 1086 | 314 | 2.73 | 0.12 % | 0.12 |
   | Wayland, at least 4.2 ms apart (a quarter refresh) | 1083 | 316 | 2.75 | 0.14 % | 0.12 |
   | Wayland, at least 8.3 ms apart (half a refresh) | 1099 | 290 | 2.72 | 0.21 % | 0.11 |
   | XWayland (Immediate) | 958 | 525 | 1.77 | 0.01 % | 1.16 |

   Four, six, nine or thirteen images stall the same way, and limiting how often a frame is presented removes the stalls (the acquire p99 falls from 2.9 to 0.12 ms) whatever the limit between 1 and 8.3 ms. So the stalls do not come from running out of buffers but from the rate of commits. The unpaced Wayland runs sit at about 1000-1100 FPS in every series, the rate the compositor sustains here, while a frame outside a stall takes 0.7-0.8 ms.
4. **Compositor load** (`top -H` during the sweep runs): the gnome-shell main thread used 39 % of a core while the unpaced client committed about 1000 frames per second, 22 % with the paced client and 22 % with the XWayland client, where the Xwayland main thread took 20 % (idle: 3 %) and does the per-frame work. The X11 and Wayland protocol traffic was not traced, so how Xwayland hands frames to Mutter is not verified; what the numbers show is that Mutter's own load stays at repaint level behind Xwayland and rises by 17 points with the native flood.
5. **Not the cause:** wgpu's wait for the GPU, the GPU itself, winit's event loop, the CPU work of the renderer (0.35-0.42 ms for prepare, encode and submit on both backends) and the frame log.

### Fix

- `choose_present_mode` replaces wgpu's `Auto*` modes with the same fallback order (vsync off: Immediate, Mailbox, Fifo; vsync on: FifoRelaxed, Fifo), so the choice can be tested and is logged with the modes the surface offers (`present mode Mailbox (the surface offers [Mailbox, Fifo])`). X11, Windows and vsync on get the mode they got before.
- When vsync is off and the chosen mode is Mailbox (a compositor without a tearing mode), `Renderer` presents at most once every `refresh period / 4` (4.16 ms at 60 Hz; never closer than 2 ms, never further apart than half a period) and draws the frames in between into an off-screen texture of the surface format. A frame that is not presented does not acquire a swapchain image, so it cannot wait for the compositor. wgpu's acquire no longer limits how far the CPU runs ahead of the GPU then, so `InFlight` keeps at most three frames in flight (`Device::poll` on the submission three frames back, the depth of the three-image swapchain X11 gets). Two frames in flight, tried first, left a p99 of 2.7 ms (the CPU then waits for the GPU whenever the compositor's own GPU work delays ours, which the `present` timer showed); three gives about 1.7 ms.
- The refresh rate comes from winit (`MonitorHandle::refresh_rate_millihertz`, the first monitor if the window has not entered an output yet), 60 Hz if unknown.
- Every frame is still drawn, but with the pacer the frames between two presents are drawn off screen and never shown. The FPS the client and the frame log report on Wayland therefore count rendered frames, not displayed ones; plain Mailbox is the same, because the compositor shows only the newest frame it has at each refresh and replaces the others before they are shown. At 1240 FPS about one rendered frame in five is presented (at most 240 presents per second at 60 Hz) and at most 60 frames per second are shown, about one in twenty. Read the FPS numbers as render throughput, not as the number of pictures the player sees. `mako-bench` uses the same renderer and is paced the same way on such a compositor.
- Cost: the picture the compositor shows is the newest presented frame, at most 4.2 ms old at 60 Hz (about 2 ms on average) instead of at most one frame time (about 1 ms); the unpaced path had its own 3-5 ms stalls before the compositor took the frame. This is an estimate: input lag was not measured.

### Results

Interleaved pairs (before, after, before, after, ...) on the quiet machine (other builds and test runs were paused): hills, view 8, 1280x720, 20 s warm-up and 30 s measured, every run started with a load average below 1.5 and no cargo, rustc, gradle or java process using CPU. "Before" is the head of `bench/vanilla-189` (`43dd08a`), "after" is this change. Commands (raw logs stay in `.local/`):

```
tools/bench-vanilla.sh --kinds "ours-before ours" --before-client <old client> --display wayland --views 8 --pairs 5
tools/bench-vanilla.sh --kinds "ours-before ours" --before-client <old client> --display x11 --views 8 --pairs 3
```

Native Wayland, every pair (median in the last row):

| pair | before: avg FPS | 1 % low | 0.1 % low | p99 ms | after: avg FPS | 1 % low | 0.1 % low | p99 ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | 943 | 105 | 49 | 4.77 | 1177 | 374 | 164 | 2.11 |
| 3 | 1063 | 251 | 140 | 3.46 | 1256 | 489 | 237 | 1.74 |
| 4 | 1064 | 245 | 124 | 3.44 | 1235 | 477 | 224 | 1.75 |
| 5 | 1024 | 160 | 57 | 3.57 | 1239 | 486 | 234 | 1.74 |
| 6 | 1113 | 251 | 143 | 3.44 | 1373 | 514 | 255 | 1.65 |
| median | 1063 | 245 | 124 | 3.46 | 1239 | 486 | 234 | 1.74 |

Pair 2 is left out: another process disturbed its "before" run (the load went from 1.31 to 2.11 during the run and one frame took 232 ms; its "after" run gave 1241 FPS and a 1 % low of 484). A sixth pair, run later, replaces it.

Medians (`tools/bench-vanilla-stats.py summary`):

| scene | view | client | display | runs | quiet start | avg FPS | 1 % low | 0.1 % low | median ms | p99 ms | CPU % of one core | RSS MB |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| hills | 8 | before | wayland | 5 | 5/5 | 1063 | 245 | 124 | 0.83 | 3.46 | 67 | 211 |
| hills | 8 | after | wayland | 5 | 5/5 | 1239 | 486 | 234 | 0.81 | 1.74 | 54 | 213 |
| hills | 8 | before | x11 | 3 | 3/3 | 961 | 512 | 463 | 1.03 | 1.88 | 68 | 201 |
| hills | 8 | after | x11 | 3 | 3/3 | 961 | 506 | 435 | 1.02 | 1.87 | 67 | 203 |

Reading it: on native Wayland the 1 % low doubles (245 to 486 FPS, in all five pairs 2.0-3.6x), the p99 frame time halves (3.46 to 1.74 ms), the average rises by 17 % (1063 to 1239 FPS) and the client needs 13 points less of a core (fewer commits, no acquire for most frames). Frames of 3 ms or more fell from 2.8-4.4 % of all frames (6.7 % in the spoiled pair) to 0.01 % (3-4 frames per run; 40 frames in the first run). The after numbers on Wayland now match X11 in 1 % low (486 vs 506) and p99 (1.74 vs 1.87 ms) and are 29 % higher in average FPS (1239 vs 961). X11 did not change (961 vs 961 FPS, 1 % low 506 vs 512). One X11 "after" run (pair 2) was worse, with a 1 % low of 339, 79 frames of 3 ms or more and one 20 ms frame; that code path is identical to before and the other two pairs differ by under 4 %, so it is taken as noise (the cause was not found). The log shows `Immediate` and no pacing on X11.

Vsync on is unchanged: the client logs `present mode Fifo (the surface offers [Mailbox, Fifo])` without the pacing line; one 15 s run each on Wayland gives 60 FPS with the old and the new client (p99 21.6 and 18.4 ms).

### What is left

- The 0.1 % low on Wayland (234 FPS) stays below X11's (435): every native Wayland run, before and after the fix, has three frames of 24-42 ms, about one every 10 s, while the X11 runs have none (except one 20 ms frame in the worse run). The sweep timers put them into the same acquire call (maximum acquire time 28-37 ms), so the compositor did not hand a buffer back for 30 ms. The cause was not investigated.
- One compositor on one machine: GNOME 50.6 / Mutter on an AMD iGPU. A compositor with `wp_tearing_control_v1` makes Mesa offer Immediate, so it is not paced (not tested here). Not measured: input lag, a discrete GPU, high-refresh displays (the interval is computed for them, not tested), view distance 12, fullscreen (Mutter can scan out a fullscreen window directly, which may change the picture).
- Frames that are not presented are drawn in full. That is what an uncapped frame rate means; a frame cap would save the work but changes what the benchmark measures.

## Windows FPS ceiling (2026-11-12)

The founder saw about 1400 FPS at most on Windows (VSync off, Max Framerate Unlimited). This section measures where the frame time goes and removes the ceiling.

Machine: Windows 11, AMD Ryzen CPU, AMD Radeon RX 6650 XT (driver 26.10.1, Vulkan; D3D12 driver 32.0.21045.16010), window 1280x720, wgpu 30.0.1, winit 0.30.13. The surface offers `[Immediate, Fifo, FifoRelaxed]` on Vulkan and `[Mailbox, Fifo, Immediate]` on D3D12, so both run Immediate without the Mailbox pacer.

### Method

Temporary timers (not committed) around every step of `App::redraw` and `Renderer::render`, averaged over blocks of 3000 frames; the client ran the demo world (`enter_demo`, release build with the `dev` feature, `--no-vsync`, `maxFps:260`) for 10-14 s per run. Backend picked with `WGPU_BACKEND`. `mako-bench` (hills, view radius 12, 1280x720, 3000 frames) gives the A/B numbers below.

### Where the time goes (client, demo world, µs per frame, typical block)

| step | Vulkan (before) | D3D12 | D3D12 + draw in `about_to_wait` (after) |
| --- | --- | --- | --- |
| winit between two frames | 52 | 48 | 15 |
| network, physics, audio, entities, UI build, mesh queue, skins | 6 | 6 | 6 |
| `get_current_texture` (acquire) | 190-340 | 4 | 4 |
| prepare + encode | 61 | 85 | 83 |
| `queue.submit` | 57 | 53 | 51 |
| `queue.present` | 285-325 | 190 | 170-210 |
| FPS | 1200-1600 (median about 1500) | 2400-2600 | 2600-3050 (median about 2800) |

Reading it: the game's own CPU work is about 6 µs per frame. On Vulkan 75-80 % of the frame is inside the AMD driver's acquire and present calls. The same frames through D3D12 (DXGI flip model with tearing) need 4 µs to acquire and about 100 µs less to present. Drawing straight from `about_to_wait` instead of `request_redraw` (which goes through a Windows `WM_PAINT` round trip) saves another 35 µs per frame. A frame latency of 1 was slower on D3D12 (about 2300 FPS) and 3 was the same as 2, so the latency stays at 2.

### Results (`mako-bench`, interleaved, after this change)

| run | backend | avg FPS | 1 % low | 0.1 % low | p99 ms |
| --- | --- | --- | --- | --- | --- |
| 1 | Vulkan | 1420 | 468 | 346 | 1.72 |
| 1 | D3D12 | 2161 | 437 | 351 | 1.89 |
| 2 | Vulkan | 1353 | 372 | 290 | 2.30 |
| 2 | D3D12 | 2138 | 468 | 364 | 1.76 |
| 3 | Vulkan | 1431 | 527 | 404 | 1.64 |
| 3 | D3D12 | 2254 | 544 | 405 | 1.52 |

Median average FPS 1420 → 2161 (+52 %); the lows and p99 are about the same (they come from other frames, not the present path). The bench already drew from `about_to_wait`, so it shows only the backend part. Startup: D3D12 needs about 90 ms more to create the device and compile the shaders with FXC (532 vs 444 ms `gpu_init`). The offscreen screenshots of the player and inventory scenes are byte-identical on both backends.

### Change

- `mako_render::backend_candidates()`: on Windows try D3D12 first, then all backends; elsewhere all backends as before. `WGPU_BACKEND` (for example `WGPU_BACKEND=vulkan`) overrides it. The client and `mako-bench` fall back to the next candidate if a backend cannot open the window surface or the device.
- The Windows client draws straight from `about_to_wait` when no frame cap is waiting; other platforms keep `request_redraw` (Wayland frame callbacks, macOS).

### What is left

- The ceiling now is driver work per frame: `present` (about 0.19 ms) plus wgpu's encode and submit (about 0.13 ms). Fewer passes or draw calls would shave the second part; the first is the driver.
- Not measured: NVIDIA and Intel GPUs on Windows (D3D12 is the usual best path there too, but not verified), fullscreen, a real server scene with many players and skins, input lag.

## World lighting (2026-11-13, Windows, CPU part only)

`mako-bench --cpu-only`, release, same machine and run order (main first, then the lighting branch). Smooth lighting and ambient occlusion read light from up to 4 cells per vertex, and chunk decode now keeps the light arrays.

| metric | main (`6acaa29`) | lighting |
| --- | --- | --- |
| meshing, 1 thread (ms) | 111.4 | 161.9 (+45 %) |
| meshing, parallel (ms) | 20.6 | 20.8 |
| chunk decode (ms) | 14.1 | 16.4 |

The client meshes on worker threads, so the parallel number is the one players feel.

## Frame time, input delay and frames on screen (2026-11-14)

Tool: `MAKO_FRAME_STATS=1` with `MAKO_FRAME_STATS_SCENE=still|turn|heavy` (also `_WINDOW=WxH`, `_FULLSCREEN`, `_SECONDS`, `_WARMUP`, `_FPS_LIMIT`, `_NOHUD`). `MAKO_FRAME_STATS_WORLD=<folder>` opens that singleplayer save (a folder in the `singleplayer` directory of the config dir) instead of the demo world, once, in the still scene; give it a longer `_WARMUP` so the chunks around the player are generated before recording. Point `MAKO_CONFIG_DIR` at a copy of the config so the run does not move the player in the real save. A run prints FPS (every drawn frame, the main figure, as in the window title, F3 and the FPS mod) and, as a labelled second value, presented frames per second (present calls), frame time lows, the spacing of shown frames, the input delay (input event to the present call of the first shown frame that uses it) and the worst frames with their slow stages.

Turn scene, RX 6650 XT, Dx12, Immediate, release, medians of 3 (full table and every A/B in draft PR #43):

| Mode | FPS (drawn) | Presented per second | Shown p99 | Input delay avg / p99 |
|---|---|---|---|---|
| Window 1280x720, before (present every 2 ms) | 6874 | 482 | - | 1.27 / 2.33 ms |
| Window 1280x720, now (every 1 ms) | 7663 | 939 | 1.32 ms | 0.72 / 1.36 ms |
| Borderless fullscreen, now (every 0.5 ms) | 4675 | 1685 | 0.87 ms | 0.63 / 1.53 ms |

Limits: one `queue.submit` costs about 0.05 ms, so about 10,000-16,000 frames drawn per second is the ceiling with one submit per frame. DXGI present calls block when presents come closer than about 1 ms (window) or 0.5 ms (fullscreen) on this PC.

## Mob culling in the frame build (2026-11-14, Windows)

Scene: `MAKO_FRAME_STATS=1 MAKO_FRAME_STATS_SCENE=heavy` (200 players, 100 mobs, moving), 1280x720, `--no-vsync`, release with `dev`, 10 s after a 4 s warm-up. Temporary per-step timers (removed) showed the frame build cost 0.30 ms of 0.48 ms, and `push_mobs` alone 0.19 ms: every mob was built into the entity mesh even when it was outside the view. `push_objects` also looked up the held item of every player and mob (0.016 ms) before skipping them.

Change: `push_mobs` skips mobs whose box (size-scaled, generous margin) is outside the view frustum, as `push_players` already did; `push_objects` skips players and mobs first. Entity quads per frame fell from 4644 to about 1040, which also shrank the entity mesh prepare (0.034 to 0.008 ms) and the arena flush (0.049 to 0.019 ms).

| metric | before | after (2 runs) |
| --- | --- | --- |
| FPS drawn | 2063 | 3816 / 4044 |
| avg frame ms | 0.485 | 0.262 / 0.247 |
| `push_mobs` ms | 0.1915 | 0.0258 / 0.0247 |
| `push_objects` ms | 0.0161 | 0.0004 / 0.0004 |

## Far LOD terrain (2026-11-15, Linux laptop, AMD Renoir iGPU, release)

`mako-bench --far CHUNKS` (hills scene, 1280x720, no vsync, radius 12 world, camera orbiting; the LOD ring-0 hole is 4 chunks). Tiles are 24x24 cells, 6x6 tiles per ring.

| far distance | rings | resident tiles | GPU memory (tile buffers) | triangles drawn per frame | tiles drawn |
| --- | --- | --- | --- | --- | --- |
| 512 chunks | 9 | 244 | 1.6 MB | 107k | 90 |
| 2,048 chunks | 11 | 304 | 2.0 MB | 133k | 111 |
| 10,000 chunks | 13 | 364 | 2.3 MB | 157k | 131 |

CPU build time: about 0.55 ms per tile on one worker thread (2 workers are used), so the first full plan takes about 0.13 s (512), 0.17 s (2,048) and 0.2 s (10,000) of CPU, and the bench settled in 70 to 230 ms wall time. Moving the camera across a 24-block boundary rebuilds only the new edge and the cut tiles. LOD CPU cost per frame (update and upload plus prepare) measured at 2,048 chunks: about 75 us.

Frame time: NOT conclusive. The baseline is 1.5 ms per frame on this machine, and other builds were running during most runs (load 4 to 14), so runs of the same setting differed by 2x. Quiet runs gave 1.48 ms without LOD and about 2.0 ms with 2,048 chunks (+35 %, +0.5 ms). The target of +10 % was not shown to be met on this iGPU. Ideas not done: fewer tiles per ring, skirts only on ring borders, one instanced draw for all tiles.

## Frame time round 3: where the frame goes on the laptop (2026-11-15)

Machine as above (Ryzen 5 PRO 5650U, Radeon Vega iGPU, RADV, Mesa 26.2.6, GNOME Wayland, Mailbox with the 1 ms pacer), 1280x720, VSync off, `profiling` profile (fat LTO), machine quiet (load below 3), interleaved runs, medians. `mako-bench` hills; "client" is the real client in the demo world with HUD (`MAKO_FRAME_STATS=1 MAKO_FRAME_STATS_DEMO=1`, 10 s). The bench now prints CPU microseconds per frame by step (`avg_step_us`).

### Breakdown (experiments on a non-LTO build, temporary switches, not committed)

Radius 12 (130k quads, 0.9 ms of the old 1.4 ms frame is GPU):

| step | frame time |
| --- | --- |
| nothing drawn (sky, clouds, clear, present) | 0.23 ms (4400 FPS) |
| world drawn into a 1x1 viewport (vertex work and triangle setup only) | 0.57 ms |
| world with a constant-colour fragment shader | 1.1 ms |
| full shader | 1.4 ms |

So vertex and setup cost about 0.35 ms, rasterising and writing pixels about 0.5 ms, the shader (two trilinear texture samples, fog) only about 0.3 ms. Overdraw is small: an occlusion query counted 0.95 samples per pixel passing the depth test in the solid pass. Making the lightmap in the vertex shader constant gained 4 % (noise level), dropping the overlay texture sample gained 0 % (764 vs 770 FPS, 6 pairs; a bit-identical `textureSampleGrad` version was tried and dropped).

Radius 32 (776k quads, 2750 draw calls): about 4 ms, 75 % of it vertex and triangle-setup bound (1x1 viewport test); fragment work is about 1 ms. CPU is not the limit here: `world.prepare` costs 0.4-1.1 ms (slot loop 40 %, indirect build 15 %, the cached flood only when the camera changes section), all hidden behind the GPU.

Client frame (demo world, before): the HUD costs about 0.13 ms of 0.75 ms; game logic, HUD and UI building together under 0.1 ms; acquire and the gate wait on the render thread are GPU back-pressure.

### Found: FP16 swapchain

The client log said `renderer ready, format Rgba16Float`. Mesa's Wayland WSI lists `R16G16B16A16_SFLOAT` first and the code took the first non-sRGB format, so the whole frame ran at 8 bytes per pixel. Fixed in `choose_surface_format` (decision row 2026-11-15).

| scene | main (`7c5a8c8`) | this branch | change |
| --- | --- | --- | --- |
| mako-bench radius 12, avg FPS (5 pairs) | 704 | 900 | +28 % |
| radius 12, 1 % low FPS | 171 | 244 | +43 % |
| radius 12, p99 frame ms | 4.48 | 3.61 | -19 % |
| mako-bench radius 32, avg FPS (3 pairs) | 247 | 267 | +8 % |
| radius 32, 1 % low FPS | 68 | 78 | +15 % |
| radius 32, p99 frame ms | 12.07 | 11.18 | -7 % |
| client demo world, avg FPS (4 pairs) | 1176 | 1539 | +31 % |
| client demo, 1 % low FPS | 310 | 355 | +15 % |

### What still limits FPS

- Triangle count: tiny quads (3-4 pixels each at radius 12, sub-pixel at 32) make the vertex stage, triangle setup and 2x2 pixel-quad shading the main cost. Far LOD terrain (other branch) and merging coplanar faces are the real levers; merging needs tiling UVs and uniform light per quad.
- `world.prepare` at radius 32 (0.4-1 ms CPU): iterate chunk columns instead of every section slot; matters on fast GPUs only.
- Culling sections wholly beyond the fog end is not pixel-identical (distant terrain above the horizon is currently drawn as a fog-coloured silhouette), so it was not done.
- Wayland without `wp_tearing_control`: only about half of the drawn frames are presented; the rest is GPU work nobody sees.

## Demo world vs singleplayer world (2026-11-15, Linux laptop)

Issue #169: the founder saw about 11,000 FPS in the old demo world on the Windows PC and at most 5,000 now. Machine: Ryzen 5 PRO 5650U, Radeon Vega iGPU, RADV, GNOME Wayland (Mailbox with the 1 ms pacer), on mains power, release with `dev`, 1280x720, `--no-vsync`, `maxFps:260`.

Same scene, old and new client (`MAKO_FRAME_STATS_DEMO=1`, still, 8 s after 4 s, interleaved, 3 pairs). Old = `1b221f8` (2026-11-13, the first commit with the frame stats tool and before #98, #99, #110, #141, #142 and #161):

| client | avg FPS (3 runs) | 1 % low |
| --- | --- | --- |
| old `1b221f8` | 1533, 1498, 1505 | 641, 535, 555 |
| main `7f8c538` | 1833, 1769, 1765 | 408, 405, 393 |

So the demo scene did not get slower on this machine: the average is about 18 % higher. The 1 % low is lower because main presents every 1 ms (about 840 presents per second instead of about 240) and more presents wait in `acquire` on Mutter; see the 1 ms pacer above.

Demo world vs a singleplayer save (`New World-2`, default video settings: render distance 12, far terrain off; `MAKO_FRAME_STATS_WORLD`, 8 s after 8 s, main with this change):

| scene | avg FPS (2 runs) | 1 % low (quiet run) |
| --- | --- | --- |
| demo world | 1880, 1773 | 348-901 |
| singleplayer world | 939, 1226 | 366 |

The first world run still generated chunks in the recording window (frames of 330-740 ms in `acquire`), so the second run is the one to compare: about 30 % slower than the demo. The stage table puts the difference in `build: hud` (0.27 ms instead of 0.02 ms). Temporary timers (not committed) split it: `push_objects` 0.19 ms and `push_mobs` 0.055 ms per frame. The save had 94 mobs and 36 dropped item stacks; every item was built into the entity mesh each frame (all its model quads, up to five copies for a big stack), whether it was in view or not, while mobs and players were already culled to the view frustum.

Reading for #169: the drop the founder saw is most likely the scene (the title screen button now opens a singleplayer world with mobs, items and terrain v2 instead of the small demo arena), not a slower renderer. Measure both scenes on the Windows PC with this tool before changing the present path.


### Objects culled to the view (2026-11-15)

Change: `push_objects` skips dropped items, XP orbs, projectiles, carts, boats, item frames and other objects whose box (2.5 blocks around the position, 3.5 for paintings) is outside the view frustum, as mobs and players already were. Fishing bobbers are always built, because their line can be on screen while the bobber is not. The cull runs before the item model lookup and lighting. Unit test: `objects_outside_the_view_are_not_built`.

Same save and settings as above, a fresh copy of the save for every run, 8 s after 10 s, 3 interleaved pairs (before = `4fab432`):

| run | before: FPS | `build: hud` ms | 1 % low | after: FPS | `build: hud` ms | 1 % low |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 1157 | 0.199 | 302 | 1171 | 0.074 | 311 |
| 2 | 1063 | 0.222 | 291 | 1149 | 0.102 | 341 |
| 3 | 1087 | 0.209 | 286 | 1145 | 0.078 | 303 |

The frame build is 0.12-0.13 ms cheaper, but FPS rises only about 5 %, because this iGPU is the limit in the world scene: `gpu wait` grew from 0.25 to 0.34 ms. A faster GPU (the Windows PC) should show more of the CPU saving; measure there with the same tool.

## Windows FPS and world start (2026-11-15, issue #169)

Machine: Windows 11, Ryzen 7 5800X (16 logical CPUs), Radeon RX 6650 XT (driver 32.0.21045.16010), window 1280x720, D3D12, Immediate with the 1 ms present pacer, release build with `dev`. Scene: the founder's singleplayer save (`MAKO_FRAME_STATS_WORLD`, still scene, 8 s after 8 s warm-up, a fresh copy of the config for every run) with the founder's options: render distance 32, Max Framerate unlimited, VSync off, far terrain off. Command: `MAKO_FRAME_STATS=1 MAKO_FRAME_STATS_WORLD="New World" MAKO_FRAME_STATS_WINDOW=1280x720 mako-client --no-vsync`. Runs of the same build differ a lot on this PC (one setting gave 2406 and 5710 FPS in two runs), so the numbers below are single runs unless said otherwise; compare the large steps, not small ones.

### Where the frame went (before)

| scene | FPS | 1 % low | 0.1 % low |
| --- | --- | --- | --- |
| world, main `4222d63` | 3297 | 586 | 249 |
| demo world, main | 4562 | 738 | 265 |

- CPU: the main thread and the render thread were each at about 100 % of one core, the other threads idle (12.5 % of all 16 CPUs). So the client was not waiting on a cap or vsync; it was bound by two serial threads. This is the "never above 10 % CPU" the founder saw.
- `encoder.finish()` on the main thread took about 140 µs per frame and was not in the stage table (now shown as `finish`). About 50 µs of it was wgpu's indirect draw validation (a compute pass that checks every multi-draw-indirect argument). An empty encoder costs 1.6 µs, one empty pass 10 µs, a pass with the depth buffer 11-16 µs; the real frame still costs 66 µs with every draw skipped, so most of the rest is fixed wgpu work per command buffer.
- `uploads` (renderer prepare, 0.10 ms) included about 0.04 ms of waiting: every buffer write waited until the render thread had finished submitting and presenting the previous frame.
- Present is not the limit here: it runs on the render thread and only once per millisecond (about 900 presents per second); its mean cost is 0.02-0.04 ms per drawn frame.
- Vulkan vs D3D12, same build, indirect validation off: 2757 vs 4287 FPS (Vulkan spends more in acquire and present). D3D12 stays the default.

### Changes and results

| step | FPS | 1 % low | 0.1 % low |
| --- | --- | --- | --- |
| before | 3297 | 586 | 249 |
| indirect draw validation off in release builds | 4287 | 1448 | 757 |
| + `finish()` on an encode thread, writes queued with the frame, acquire waits only for the previous present | 4858, 5052 | 1358, 1476 | 972, 1022 |
| same build, 320x180 window | 9249 | 1755 | 830 |

- Queue depth: three queued frames instead of two gave 4815 FPS but a 1 % low of 370 (more frames waiting in the GPU queue), so two stay. Two vs three GPU frames in flight made no clear difference (5635, 5652 vs 4061, 5710).
- GUI item models (hotbar blocks) are now drawn in the main pass instead of three extra passes when no blur is active: `finish()` 87 to 78 µs, within noise in FPS.
- Final interleaved series at the end of the day (the PC was slower then, other work was running): before 1899, 2186, 2113 FPS; after 2903, 3686, 2725 FPS (+27 % to +69 %).
- None of these changes is visible: same frames, same pixels, same 20 Hz ticks and packets.

### What limits FPS now

- At 1280x720 the frame is GPU-bound (about 0.2 ms): 320x180 nearly doubles the FPS. Skipping single parts (temporary switch, not committed) raised FPS by 40-57 % each for terrain, entities, clouds and the HUD. Clouds follow the render distance (32 here), so the fancy cloud ring is large and drawn twice (depth pass, then colour), like vanilla; a smaller ring would change the look, so it is not done.
- CPU per frame: `finish` about 80 µs on the encode thread, buffer writes plus `submit` about 80 µs on the render thread (123 KB of frame data in 5 writes per frame, mostly entity and HUD vertices). 10,000 FPS needs both under 100 µs and a GPU frame under 100 µs.
- Not measured: why runs of the same build differ by up to 2x (GPU clocks, DWM composition mode and overlays are the suspects; PresentMon is not installed on this PC), borderless fullscreen at 1280x720 (fullscreen runs at the monitor size, so it is not comparable), input latency, the benchmark mode itself (written after the founder asked to stop measuring).

### Singleplayer world start

Release, three runs each, from the start of `enter_world` to the first frame drawn in the world and to all chunks around the player (5 chunk view) being generated and meshed. Log lines: `world start: opened in X ms, first frame after Y ms` and `world start: terrain around the player ready after Z ms`. Since `perf/playable-in-1s` there are two more lines, `world start: chunks within 8 of the player meshed and uploaded after X ms` (and the same for 12); `--benchmark` prints them as `world start: radius 8 ready after X ms, ...` and saves them under `world_start` in the result file.

| world | opened | first frame | terrain ready |
| --- | --- | --- | --- |
| existing save, before | 99-104 ms | 115-135 ms | 274-325 ms |
| existing save, after | 51-60 ms | 72-83 ms | 176-189 ms |
| new world, before | 130-198 ms | 155-236 ms | 339-441 ms |
| new world, after | 56-57 ms | 82-95 ms | 168-170 ms |

Change: the 7x7 chunks around the player are generated on several threads when the world opens, the rest of the view on up to four terrain threads instead of one, and the spawn position is searched once instead of twice (terrain v2 generates whole chunks while searching). Far terrain was off in these runs.

### Benchmark mode

```
mako-client --benchmark [--seconds 60] [--warmup 10] [--size 1280x720] [--fullscreen] [--backend dx12|vulkan|gl|metal] [--no-mobs] [--far <chunks>]
    [--far-detail low|high] [--render-distance <2-64>] [--exact <2-64>] [--view x,z,yaw,pitch,lift] [--graphics fast|fancy] [--smooth-lighting off|min|max] [--result <file.json>]
```

The launcher has a **Benchmark** button next to Singleplayer that starts the same run with the defaults. Like singleplayer it needs a signed-in account that owns Java Edition (the Dev build also runs it offline).

- Scene: a fresh local world (seed 1808009, terrain v2, creative) created in `<config>/benchmark/worlds` for every run, the player at the world spawn looking straight south, the HUD on, the player's own video options (render distance, clouds, smooth lighting). VSync and the Max Framerate cap are off for the run, and the window losing focus does not pause it. Nothing is sent to any server. `--no-mobs` spawns no animals or monsters in the benchmark world, to measure the engine alone; normal play is unchanged. `--far <chunks>` sets Far Terrain for this run only (0 is off, up to 10000); without it the player's own Far Terrain option is used. The JSON records `scene.far_distance` and a `far_terrain` block (resident and drawn tiles, triangles, draw calls, GPU bytes). `--far-detail` and `--graphics` override Far Detail and Graphics (Fast makes leaves opaque, like vanilla) for this run; the JSON records `scene.far_detail` and `scene.graphics`. `result.phases` holds the CPU time per frame stage (game tick, HUD, UI, mesh, acquire, uploads, draw building, submit, present, GPU wait, title, input, finish), the same table the client prints to stderr.
- Output: a summary on stdout (in the launcher's client log) and a JSON file `<config>/benchmark/results/benchmark-<unix time>.json` (on Windows `%APPDATA%\mako-client\benchmark\results`). The file has the version, build hash (when `MAKO_BUILD_HASH` was set at build time), seed, average FPS, 1 % and 0.1 % lows, p99 and worst frame, a frame time histogram, frames for every second, presents per second, GPU name, vendor id, driver, backend, present mode, resolution, window mode, CPU name and the number of logical CPUs.
- FPS counts every drawn frame (as the title bar and F3 do); presents per second are the frames handed to the screen.
- Quick setup flags (#333): `--render-distance`, `--graphics` and `--smooth-lighting` override the player's options for this run only (nothing is saved). `--result` writes the JSON (and the screenshot as `.png` next to it) to that path instead of the results folder; a run that fails to start writes `{"error": ...}` there. The JSON also records `scene.graphics`, `scene.smooth_lighting`, `ram_gb` and `refresh_hz`. Without a sign-in, a release build still runs the benchmark but caps warm-up plus measurement at 30 s, so Quick setup works before the first sign-in. Without a sign-in it also refuses `--connect`, so the run can only measure a world of its own.
- Backend: on Windows try the default (D3D12) first, then `--backend vulkan`; on NVIDIA and Intel the faster one can differ from AMD, so run both. `--backend` also works without `--benchmark` and then uses only that API. `--prefer-backend <api>` (what the launcher passes for a saved API) tries that API first and falls back to the default order.
- Linux: a bare Xorg session without a compositor is the fastest path (Immediate). XWayland also offers Immediate. Native Wayland only offers Immediate when the compositor has `wp_tearing_control_v1`; without it the client uses Mailbox with the present pacer (see above). On Windows a borderless fullscreen window can get independent flip (direct scan-out) while a normal window is composed by DWM; check the present path with PresentMon when comparing numbers.

## GPU timing per section and GPU cuts (2026-11-15, issue #169)

Measured on 2026-11-15 on the RX 6650 XT PC. All FPS numbers in this section are from a background window with Roblox running in the foreground (checked with GetForegroundWindow during every run: foreground window `Roblox`, not Mako; occlusion was not measured). They are not representative and must not be compared with the earlier ~5k numbers. Windows throttles background and occluded windows (EcoQoS, DWM, present path); this is a likely cause of the unexplained 2x run-to-run variance seen earlier (for example 5k vs 11k). Confirm with a foreground run later.

### GPU timing

Every frame stats run (`MAKO_FRAME_STATS=1 ...`) and every `--benchmark` run now times the frame on the GPU with timestamp queries. `MAKO_GPU_TIMING=0` turns it off (to check that the timestamps themselves do not cost FPS).

- Mode `per section` (D3D12 and Vulkan on desktop GPUs, needs `TIMESTAMP_QUERY_INSIDE_PASSES`): a timestamp after each part of the world pass and after the later passes. Sections: sky, far terrain, terrain opaque, terrain cutout, entities (boxes, entity shadows, entity models), block entities (tile entities, cracks, block outline), translucent, weather, clouds, particles (with beacon beams), hand (with the water overlay), hud and text (with GUI item models), post and blur (motion blur, menu blur, panorama).
- Mode `per pass` (timestamps only at pass begin and end): only `world pass`, `hand` and `hud and text`.
- Mode `unsupported`: no GPU table.
- Results are read back 1 to 8 frames late from a ring of 8 readback buffers that are mapped on the render thread after submit, so nothing waits for the GPU. Frames without a free buffer count as `frames not measured`.
- Since 2026-11-16 only one frame in eight is timed (averages stay valid; `frames` counts the timed frames, and the max is the worst timed frame). This cuts the timestamp, resolve and readback work from the other seven frames, so benchmark FPS is closer to normal play, which never times the GPU. Results before this date carry the full per-frame cost.
- Output: a `gpu section` table after the CPU stage table (mean ms per frame, max ms, share of the GPU frame), the same in the benchmark stdout summary, and `result.gpu` in the benchmark JSON (`mode`, `frames`, `skipped_frames`, `avg_frame_ms`, `max_frame_ms`, `sections[]` with `name`, `avg_ms`, `max_ms`, `share_percent`).
- Timestamps inside a pass are a guide, not exact: the GPU overlaps work, so a section can look cheaper or dearer than it is. Compare sections between runs, and check a cut by FPS too.

### GPU and CPU cuts (all on by default, none changes the picture)

- Sky after solid terrain: the sky now draws at a depth just in front of the far plane, after opaque and cutout terrain, with a depth test, so sky pixels behind terrain are skipped. With far terrain on, the old order stays.
- Fancy clouds: faces now wind outward and back faces are culled in both cloud passes (unless the camera is inside a cloud), so about half the cloud triangles are not rasterized. The depth pre-pass uses an empty fragment shader. The two passes stay: the second blends at 80 % alpha and needs the depth of the nearest cloud face, like vanilla.
- Terrain: opaque and cutout are timed apart. They were already drawn front to back, opaque without `discard`, with one multi-draw-indirect call per page and pass.
- World prepare: when the camera and the sections did not change since the last frame, the visible list, draw groups and indirect commands are reused (only the indirect upload repeats). This helps the still benchmark scene most. The quad count for F3 no longer walks every section a second time when multi-draw is on.
- HUD: samples at mip level 0 explicitly (all HUD textures have one mip). The HUD was already one batched draw.
- Small CPU items: the entity shadow vertex list is reused instead of allocated every frame; the tile entity uniform is not written when there are no tile entities.

### Results (2026-11-15, background window, Roblox running, not representative)

Release build with `dev,frame-log`, 1280x720, D3D12, `--no-vsync`, singleplayer save `New World` (render distance 32, still scene, 8 s after 8 s warm-up, fresh config copy per run). The log showed `gpu timing: per section`. No shader, WGSL or validation errors in any run.

| run | GPU timing | FPS | 1% low | 0.1% low | gpu frame avg |
|---|---|---|---|---|---|
| 1 | on | 3041 | 286 | 185 | 0.221 ms |
| 1 | off | 4220 | 347 | 297 | none |
| 2 | on | 2722 | 277 | 184 | 0.248 ms |
| 2 | off | 4085 | 320 | 236 | none |
| 3 | on | 3930 | 317 | 254 | 0.162 ms |
| 3 | off | 2904 | 255 | 156 | none |
| mean | on | 3231 | | | |
| mean | off | 3736 | | | |

The spread inside one setting is larger than the gap between settings, so no conclusion about the cost of the timestamps is possible from a background window. Repeat in the foreground.

`gpu section` table, run 1 (timing on):

```
gpu section        mean ms    max ms   share
sky                 0.0034    1.6621    1.5%
terrain opaque      0.0442    1.1390   20.0%
terrain cutout      0.0826    2.1157   37.4%
entities            0.0001    0.0007    0.0%
block entities      0.0001    0.0411    0.0%
translucent         0.0002    0.3452    0.1%
weather             0.0001    0.0002    0.0%
clouds              0.0040    0.4918    1.8%
particles           0.0001    0.0003    0.0%
hand                0.0085    0.4004    3.8%
hud and text        0.0196    0.3548    8.9%
post and blur       0.0585    1.7812   26.4%
```

Terrain cutout, post and blur, and terrain opaque cost the most in runs 1 to 3; clouds are about 0.004 ms, far below terrain.

`mako-client --benchmark --seconds 20` (background window, Roblox in the foreground): average 3823 FPS, 1% low 328, 0.1% low 236, p99 2.672 ms, worst 6.93 ms. 76453 frames rendered, 721 presents per second (about 14,400 presented). `result.gpu` in `benchmark-*.json`: mode `per section`, 76458 frames, 0 skipped, avg 0.143 ms, max 4.60 ms. Shares: sky 6.2 %, terrain opaque 21.1 %, terrain cutout 14.5 %, clouds 4.1 %, hand 6.3 %, hud and text 8.0 %, post and blur 38.4 % (0.055 ms with no blur active; worth a look). The launcher Benchmark path was not run (needs clicks).

### What to measure

1. Same build, `MAKO_GPU_TIMING=0` vs default: FPS should be the same within noise.
2. The `gpu section` table at 1280x720: expect the sum near the 0.2 ms GPU frame seen before; clouds should be lower than terrain now.
3. FPS vs the 4858-5052 FPS run above (same scene and command).
4. Look at the sky at sunrise and sunset, stars at night, the sun and moon behind hills, fancy clouds from below, from above and from inside a cloud: nothing should look different from the previous build.

## Foreground, full power (2026-11-15, issue #169)

Machine: Windows 11, Ryzen 7 5800X, Radeon RX 6650 XT, monitor 2560x1440, D3D12, Immediate with the 1 ms present pacer. Release build with `dev,frame-log`, `--no-vsync`, Roblox and Valorant closed, normal priority, all cores. Branch = `perf/windows-fps-169` at `09d5740`. Main = `5207adf` (built in a separate worktree with its own target folder, same features, removed afterwards). Every run: a fresh copy of the config, the Mako window brought to the front with `SetForegroundWindow`, and `GetForegroundWindow` sampled about every 0.7 s. Every run was 100 % foreground except where noted. World runs: singleplayer save `New World` (render distance 32, still scene), 8 s warm-up, 10 s recorded. Runs were interleaved (branch with GPU timing, main, branch without GPU timing).

An earlier set of series was thrown away: the runner kept `MAKO_*` variables from one run in the next (for example `MAKO_GPU_TIMING=0` and `MAKO_FRAME_STATS_WORLD` leaked into later runs, so GPU timing was off and the demo scene was not the demo). All numbers below are from a clean series where every run starts with no `MAKO_*` variables left over.

### Top FPS

14268 FPS: demo scene, 1280x720, branch (GPU timing on). Next: 12221 in the benchmark scene at 1280x720 (earlier series, GPU timing off). Singleplayer `New World` at 1280x720 stays near 4400-5000.

### Singleplayer world, 1280x720 (3 interleaved rounds)

| run | FPS | 1 % low | 0.1 % low |
|---|---|---|---|
| branch, GPU timing on, 1 | 4497 | 1559 | 785 |
| branch, GPU timing on, 2 | 4387 | 1088 | 649 |
| branch, GPU timing on, 3 | 4414 | 1041 | 592 |
| branch, GPU timing off, 1 (25/26 foreground samples) | 4996 | 1944 | 1061 |
| branch, GPU timing off, 2 | 4406 | 1554 | 707 |
| branch, GPU timing off, 3 | 4657 | 1821 | 829 |
| main, 1 (18/26 foreground samples, window lost focus) | 2606 | 518 | 208 |
| main, 2 | 3316 | 1331 | 699 |
| main, 3 | 3431 | 1288 | 655 |

| | mean FPS | mean 1 % low |
|---|---|---|
| branch, timing on | 4433 | 1229 |
| branch, timing off | 4686 | 1773 |
| main (runs 2 and 3) | 3374 | 1310 |

The branch is about 31 % faster than main (timing on) and 39 % faster (timing off). The GPU timestamps cost about 5 % of FPS and make the 1 % low worse (the readback adds rare 2 ms frames; `gpu max` is about 2 ms in these runs); the FPS spread inside one setting is about as large as the gap, so treat 5 % as an upper estimate. Presented frames are 880-910 per second in all of them.

`gpu section` table, branch, timing on, run 2 (the sum is 0.1418 ms; `post and blur` is below 0.0001 ms and not listed):

```
gpu section        mean ms    max ms   share
sky                 0.0049    1.5409    3.5%
terrain opaque      0.0897    0.2371   63.3%
terrain cutout      0.0360    1.9529   25.4%
entities            0.0014    0.1930    1.0%
block entities      0.0012    0.1895    0.8%
translucent         0.0002    0.1570    0.1%
weather             0.0001    0.0008    0.0%
clouds              0.0034    0.1878    2.4%
particles           0.0001    0.0041    0.1%
hand                0.0024    0.1570    1.7%
hud and text        0.0024    0.1480    1.7%
```

The GPU frame averaged 0.141-0.142 ms in all three runs (about 62 % of the 0.23 ms frame time). Terrain opaque and cutout are 89 % of it.

### Other scenes (branch, timing on)

| scene | run | FPS | 1 % low | 0.1 % low | presented/s | gpu frame avg |
|---|---|---|---|---|---|---|
| world, borderless fullscreen 2560x1440 | 1 | 4339 | 1530 | 585 | 1597 | 0.087 ms |
| world, borderless fullscreen 2560x1440 | 2 | 2383 | 550 | 174 | 1399 | 0.274 ms |
| world, 320x180 window | 1 | 4700 | 1848 | 820 | 890 | 0.056 ms |
| world, 320x180 window | 2 | 4833 | 1885 | 827 | 890 | 0.031 ms |
| world, 320x180 window | 3 | 4880 | 1809 | 785 | 899 | 0.048 ms |
| demo scene, 1280x720, branch | 1 | 10378 | 2251 | 1260 | 946 | 0.061 ms |
| demo scene, 1280x720, branch | 2 | 14268 | 2883 | 1465 | 960 | 0.032 ms |
| demo scene, 1280x720, main | 1 | 8409 | 2744 | 1601 | 948 | none |
| demo scene, 1280x720, main | 2 | 8478 | 2685 | 1537 | 947 | none |

- The demo scene is `MAKO_FRAME_STATS=1 MAKO_FRAME_STATS_DEMO=1 MAKO_FRAME_STATS_WINDOW=1280x720`. Branch mean 12323 FPS against 8444 for main (+46 %). The founder's ~11k in the old demo is reproduced on the branch (and 8.4k on main), so the demo is much cheaper than the singleplayer world.
- 320x180 gives no gain over 1280x720 any more (4804 against 4433-4686). Earlier (background window) it nearly doubled FPS. The GPU frame is now 0.03-0.14 ms, so the frame is bound by the CPU side (about 0.2 ms: `build: hud`, `submit`, `uploads`, `finish`), not by pixels.
- Fullscreen run 1 (4339) is as fast as the window; run 2 (2383) is the slow state of the same bimodal behaviour seen in other scenes. In fullscreen about 1400-1600 frames per second are presented (not 900), so the 1 ms present pacer does not limit it the same way.
- `gpu section` in the demo (run 2): sky 22.5 %, terrain opaque 51.2 %, clouds 10.7 %, hand 6.6 %, hud and text 7.3 %, terrain cutout 0.8 %. In fullscreen (run 1): terrain opaque 42.0 %, sky 31.4 %, hand 8.2 %, clouds 7.4 %, terrain cutout 6.1 %.

### `mako-client --benchmark --seconds 30` (foreground 57/57 samples both runs, 1280x720, window, Immediate, timing on)

| run | FPS | 1 % low | 0.1 % low | p99 | worst | frames | presents/s | result.gpu |
|---|---|---|---|---|---|---|---|---|
| 1 | 8826 | 2014 | 1130 | 0.306 ms | 2.75 ms | 264787 | 940 | per section, 264788 frames, 0 skipped, avg 0.0704 ms, max 1.95 ms |
| 2 | 6339 | 2378 | 1070 | 0.270 ms | 3.01 ms | 190169 | 928 | per section, 190171 frames, 0 skipped, avg 0.0457 ms, max 1.92 ms |

Shares: run 1 sky 11.8 %, terrain opaque 27.1 %, terrain cutout 47.9 %, clouds 4.9 %, hand 3.7 %, hud and text 2.8 %. Run 2 sky 17.4 %, terrain opaque 43.2 %, terrain cutout 18.9 %, clouds 7.3 %, hand 5.9 %, hud and text 4.1 %. Rendered frames are about 7 to 9 times the presented ones. Earlier benchmark runs in the discarded series (GPU timing off by mistake) gave 7314, 12221, 8614, 8624 and 8448 FPS, so the benchmark spans 6.3k to 12.2k in the foreground.

### Foreground against covered window (world, 1280x720, branch, timing on)

| run | FPS | 1 % low | 0.1 % low | foreground samples |
|---|---|---|---|---|
| foreground 1 | 4888 | 1888 | 831 | 26/26 |
| foreground 2 | 4849 | 1996 | 934 | 26/26 |
| covered (maximized Notepad on top) 1 | 3275 | 770 | 528 | 5/25 |
| covered 2 | 4152 | 2060 | 1204 | 5/25 |

Covered mean 3714 FPS against 4869 in the foreground (-24 %, range -15 % to -33 %); the lost-focus main run (2606) is in line. So the background or occluded penalty is confirmed but it is about 1.3x, not 2x. It does not explain 5k against 11k: in the foreground the same build still went from 6.3k to 12.2k (benchmark), 10.4k to 14.3k (demo) and 2.4k to 4.3k (fullscreen) between runs of the same setting, while the world at 1280x720 stays tight (4387-4996). The cause of the bimodal runs is still unknown (GPU clock state and DWM presentation mode are the suspects; PresentMon is not installed).

### Notes

- No shader, WGSL or validation errors and no panics in any run of the clean series.
- Not measured: PresentMon (present path, independent flip in fullscreen), Vulkan, input latency.

## Run-to-run swing (2026-11-15, issue #169)

Same PC (Ryzen 7 5800X, RX 6650 XT, 2560x1440 monitor, power plan High performance), D3D12, Immediate with the 1 ms present pacer, release build with `dev,frame-log`, `mako-client --benchmark --seconds 30` (10 s warm-up, 1280x720 window) unless noted. Every run: no `MAKO_*` variables left over, the window pushed to the front with `SetForegroundWindow` and `GetForegroundWindow` sampled every 0.7 s (57 samples per run), `typeperf` sampling `% Processor Performance`, `% Processor Time` and GPU 3D use every second. Config: the founder's own (`%APPDATA%\mako-client`, mods file `offline-MakoDev.json`) unless "fresh" (a copy of `options.txt`, `servers.json`, `settings.json` only, no mods file, like the earlier series).

### What was logged

- New in frame stats and the benchmark (`result.threads` in the JSON, `thread main|encode|render:` lines on stderr): for the main, `mako-encode` and `mako-render` threads, which logical CPU they ran on (`GetCurrentProcessorNumber`, sampled every 16th frame), how often the CPU changed between samples (`moves`) and how often the thread went to sleep after its 300 µs spin (`sleeps`).
- New in the benchmark (`world` in the JSON, `terrain:` line on stdout): terrain sections, visible, occluded, quads and draw calls at the end of the run.
- A temporary timer inside the `build: hud` stage (the scene build on the main thread, not committed) and a temporary count of the mobs drawn per frame.

### Threads, power throttling, timers: no effect

| setting (same build, founder config) | runs (FPS) |
| --- | --- |
| default | 5965, 5815, 5684, 6336, 6063, 6538, 5770 |
| process affinity one logical CPU per core (`0x5555`, no SMT sharing) | 5826, 5523 |
| process priority High | 6322, 6288 |
| main, encode, render pinned to CPUs 2, 4, 6 | 5968, 5824 |
| thread priority above normal + thread and process EcoQoS off + `timeBeginPeriod(1)` | 4784 (window lost focus, 22/57), 6212 |
| all of the above | 5914, 5840 |

- The threads move a lot (the render thread changes CPU at about 6 of 10 samples), main and encode often share core 0 (CPUs 0/1) or core 4 (CPUs 8/9), sleeps are rare (under 2,500 in 30 s for 180,000 frames). None of this matched the fast or slow runs, and none of the settings moved the result outside the spread. CPU `% Processor Performance` was 116-122 % in every run. So no thread or power API change was committed.

### The variable that matches: animals in view

`build: hud` (the scene build: entities, mobs, hand, shadows) was the stage that changed between the old fast and slow runs (earlier series, fresh config):

| old run | FPS | `build: hud` mean |
| --- | --- | --- |
| E_bench_2 | 12221 | 0.026 ms |
| L_bench_1 | 10657 | 0.041 ms |
| R_bench_1 | 8826 | 0.030 ms |
| E_bench_1 | 7314 | 0.088 ms |
| R_bench_2 | 6339 | 0.105 ms |

Inside it, only `push_mobs` changed. Mobs drawn per frame, with the blur fix below:

| run | FPS | mobs drawn per frame | `push_mobs` mean |
| --- | --- | --- | --- |
| M4 | 8764 | 15.3 | 0.043 ms |
| M2 | 7021 | 25.0 | 0.075 ms |
| M3 | 6556 | 24.8 | 0.088 ms |
| M1 | 5656 | 36.9 | 0.109 ms |

Each visible mob costs about 3 µs of main-thread CPU per frame (the model is built on the CPU like vanilla). The benchmark world creates its animals when chunks are generated, from a random generator seeded by the clock and fed chunk by chunk in the order the terrain threads finish, so every run had a different herd in front of the camera. This is the 2x swing in the benchmark (and the demo-free world scenes with mobs walking in and out of view), not Windows scheduling.

Fix (`c5667f2`): each chunk's animals now come from a generator seeded by a session seed and the chunk position, so the order the chunks arrive in no longer matters (like vanilla, where chunk animals depend on the world seed and chunk position). The benchmark uses a fixed session seed (the world seed). Normal play keeps a clock seed.

### Second cut: region blur that was never drawn

The founder's FPS counter has `blur: true` and `background: false`. With any HUD mod set to blur, the frame ran the blur (two blur passes, a copy pass, no merged overlay) although nothing sampled the blurred image: `finish` on the encode thread was 0.088 ms with the founder's config against 0.037 ms with a fresh one, and `post and blur` was 0.049 ms of GPU time (46 % of the GPU frame). Now the region blur only runs when the HUD actually draws a blurred panel this frame (`a542b03`). Same pixels.

### Before and after (interleaved, founder config, foreground 57/57 in every run)

| build | runs (FPS) | min | max | mean |
| --- | --- | --- | --- | --- |
| before (`bd5e5a9` + thread log) | 5734, 5006, 6252, 6265 | 5006 | 6265 | 5814 |
| after (`c5667f2`) | 3902, 6902, 7035, 6798 | 3902 | 7035 | 6159 |
| after, without the GPU outlier | 6902, 7035, 6798 | 6798 | 7035 | 6912 |
| after, separate series (`P4`, same code) | 6851, 6960, 6940, 6868 | 6851 | 6960 | 6905 |
| after, separate series with terrain stats (foreground 57/57) | 6893, 6900 | | | |

- The same mobs now: 24-26 drawn per frame in every after run (before: 15 to 37).
- 7 of 8 after runs land at 6.8-7.0k (spread under 3.5 %). The founder config is now +19 % (6912 against 5814 mean) on top of the steadier number.
- Fresh config without the mods file, blur fix only, random mobs: 9744 and 10206 FPS.

### Still open: a rare slow GPU state for terrain

One run in eight (`AB-B1`, 3902 FPS) was GPU-bound: GPU frame 0.194 ms instead of 0.045 ms, all of it terrain (`terrain cutout` 0.127 ms instead of 0.0086 ms, `terrain opaque` 0.054 instead of 0.0195 ms), while sky, clouds and HUD were as fast as usual. So it is not the GPU clock (that would slow every section). It held for the whole run. Before the fix the same happens: cutout 0.030-0.034 ms in `AB-A1` and `AB-A2`, 0.0085 in `AB-A3` and `AB-A4`, and earlier runs showed cutout at 18-48 % of the GPU frame. In the terrain-stats series, 5 of 6 runs ended with 88 visible and about 148 occluded sections (68,000 quads, cutout 0.0086 ms) and one ended with 76 visible and 20 occluded sections (cutout 0.0198 ms), so the visibility (cave culling) result or the terrain itself (trees across chunk borders) differs between runs. The `terrain:` line in the benchmark now records this per run; the next step is to log it per second and compare a slow and a fast run.

The last four runs of that series (`T3` to `T6`) lost the foreground (22, 32, 0 and 0 of 57 samples) because the PC was in use, so measuring stopped there.

## CPU frame cuts without measurement (2026-11-16, issue #169)

The founder was using the PC, so these changes are checked only by unit tests and by byte-identical offscreen screenshots (`--screenshot` before and after for `mobs`, `mobs-farm`, `particles`, `clouds-fancy`, `clouds-sunset`, `weather-rain`, `weather-thunder`, `lighting`, `hand-block-new`, `inventory-hud`, `mods-hud`; `tiles` differs between two runs of the same build because the beacon beam animates with wall time, and looks the same). **Not measured yet:** run interleaved benchmarks (`--benchmark --no-mobs`, at least 4 runs each, foreground only) before and after each change.

- `--no-mobs` benchmark option: no animals or monsters spawn in the benchmark world, to measure the engine alone.
- Fewer buffer writes per frame. Every `queue.write_buffer` makes wgpu create a staging buffer, and the render thread applies the deferred writes before submit. The UI screen uniform (written every frame because of the glint clock), the cloud, tile entity, entity shadow and particle uniforms now live in the shared frame uniform buffer (one write), and shadow vertices and particle instances go into the frame arena (one write). A still frame with clouds now has 2 buffer writes instead of 4; with shadows, particles and tile entities, 2 instead of up to 12.
- Entity shadows used the raw queue, so their writes skipped the deferred write list and could reach the GPU before the previous frame was submitted. They now go through the frame buffers like the rest.
- GPU timing in benchmark and frame stats runs times one frame in eight (see GPU timing above).

## Input latency log (2026-11-16, issue #169): not measured yet

Tool only; no numbers have been recorded with it yet.

Build with the dev-only `frame-log` feature and set `MAKO_LATENCY_OUT=<file.csv>`. The run keeps VSync and Max Framerate from the options (unlike `MAKO_BENCH_OUT`), starts counting at the first in-game frame and closes the client after `MAKO_LATENCY_SECONDS` (default 20) following `MAKO_LATENCY_WARMUP` (default 0) seconds. Example in PowerShell: `$env:MAKO_LATENCY_OUT='latency.csv'; cargo run --release -p mako-client --features dev,frame-log -- --no-vsync`, then join a world, move the mouse and load chunks. It can run together with `MAKO_FRAME_STATS=1`, which adds the GPU time per section.

One CSV row per frame that was shown (present call returned on the render thread):

- `frame_ms`: time since the previous shown frame.
- `input_to_present_ms`: first input event (mouse motion, key or mouse button) the frame used, to present returning. Input from frames that were drawn but not shown counts for the next shown frame. Empty when the frame had no new input.
- `input_age_ms`: that input event to the camera read.
- `camera_to_present_ms`: camera read to present returning.
- `pump_ms`: mesh queue time since the previous shown frame (it now runs after the frame is handed to the render thread).
- `acquire_ms`, `draw_ms`, `wait_ms`: main thread: surface acquire, uploads plus encoding, time blocked on the frame threads.
- `submit_ms`: hand-off to the frame threads until submit returned (encode thread `finish`, queueing, deferred writes, submit).
- `present_ms`: the present call.
- `unshown_frames`: frames drawn but not shown since the previous shown frame (present pacer).
- `mesh_pending`: mesh queue length.

The header has the adapter, backend, present mode, VSync, the frame cap and summaries (count, mean, median, p99, max) for all, loading (mesh queue not empty) and idle frames.

This is not input to photon. The OS input stack, the compositor, frames queued in the driver and scanout are outside it; measure those with PresentMon or a camera.
## One-chunk terrain and the FPS numbers since 2026-11-15 (issue #169)

Every release build since 4ecbf2e turned off wgpu's indirect draw validation. On D3D12 wgpu only gives `@builtin(instance_index)` the `first_instance` of an indirect draw when that pass runs (see the `VALIDATION_INDIRECT_CALL` docs in wgpu-types). The terrain shader reads the section origin by instance index, so every section used slot 0's origin and all terrain was drawn on top of one chunk. The stats still counted the sections as drawn. Fixed in 0c10b0f: validation stays on whenever the instance can pick D3D12 (it is off only for Vulkan-only instances).

So every release FPS number after 4ecbf2e, on this branch and on `test/dev-2026-11-16`, is from a frame without real terrain, including the 9-11k FPS runs. The three runs of 2026-11-16 11:57-11:58 (8696, 9275, 9169 FPS) also had 0 sections: the benchmark world did not open (`cannot remove the previous benchmark world`), and the run measured the empty scene.

`mako-client --benchmark --seconds 10 --warmup 8 --no-mobs`, 1280x720 window, D3D12, Immediate, RX 6650 XT, `test/dev-2026-11-16` with the fix merged, no `MAKO_*` variables, the founder's apps (Discord, Medal) running:

| Build | Terrain on screen | Sections / visible / quads | FPS |
|---|---|---|---|
| validation off (before the fix), 5 s | no, sky only | 629 / 88 / 68042 | 14428 |
| fix, run 1 | yes | 634 / 90 / 70228 | 2306 (outlier, 1 % low 154) |
| fix, run 2 | yes | 629 / 87 / 68041 | 6590 |
| fix, run 4 | yes | 683 / 95 / 67669 | 6817 |
| fix, run 5 | yes | 795 / 92 / 46248 | 9226 |

With real terrain the build runs at 6.6-6.8k FPS in the usual scene (629-683 sections). Runs 4 and 5 loaded a different set of sections, so the benchmark scene is not fixed yet: the drawn quad count is now in the result and must match before two runs are compared.

## Render distance 64 load and FPS (2026-11-18, issues #200 and #215)

`mako-client --benchmark --no-mobs`, 2560x1440 window, RX 6650 XT, D3D12, two runs each, before = `main` at 692d360, after = `perf/rd64-fast`. Two headless bots from another task ran at the same time. "Full view" is the benchmark's "full view ready" time; FPS, 1 % low and worst frame are from the 60 s measured part.

| Render distance | Build | Full view | Radius 8 | FPS | 1 % low | Worst frame | GPU per frame |
|---|---|---|---|---|---|---|---|
| 32 | before | 3.9 / 3.7 s | 279 / 312 ms | 582 / 587 | 147 / 149 | 8.4 / 8.0 ms | 1.67 ms |
| 32 | after | 2.4 / 2.4 s | 375 / 361 ms | 1132 / 1125 | 259 / 258 | 5.2 / 5.0 ms | 0.88 ms |
| 64 | before | 34.4 / 39.0 s | 352 / 353 ms | 167 / 151 | 47 / 36 | 29.9 / 43.8 ms | 3.89 ms |
| 64 | after | 8.3 / 8.8 s | 329 / 335 ms | 458 / 471 | 86 / 110 | 106.7 / 19.1 ms | 2.06 ms |

Headless (`sandbox::tests::render_distance_load_and_frames`, release, `MAKO_LOAD_VIEW`): with the 256 MiB heap every fifth vertex page the load pump's worst frame was 20 ms at render distance 32; with pages made on the `vertex page` thread in 4 to 32 MiB blocks it was 5 ms on an idle PC (worst load frame 22 to 9 ms). With other builds running both numbers are noisy (pump worst 16 to 18 ms). At render distance 64 the GPU still draws about 6.8 M quads per frame from the spawn view; GPU occlusion culling and the far horizon (#215) are the next steps.

## Visible-first loading (2026-11-18, issue #215 step 1)

Headless, `sandbox::tests::render_distance_load_and_frames` (release, `MAKO_LOAD_VIEW`), RX 6650 XT, D3D12, 2560x1440 offscreen, camera yaw 0 and pitch -0.1 at spawn. "Front" is the new world start time: every column in the horizontal view cone is loaded and every section that `WorldRenderer::sees` (frustum, not known hidden) is meshed and uploaded. "Before" is the same build with the visible tier turned off (pure distance order), so the front metric is measured the same way. The founder was playing the Dev build during the before run at render distance 64 (its steady FPS line is not usable, and its load times are a little slow); the after run at 64 was on an idle PC.

| Render distance | Order | Radius 8 | Radius 12 | Front view | Full view |
|---|---|---|---|---|---|
| 32 | distance (before) | 292 ms | 489 ms | 2.56 s | 2.56 s |
| 32 | visible first | 321 ms | 520 ms | 1.76 s | 2.79 s |
| 64 | distance (before, PC busy) | 326 ms | 503 ms | 10.3 s | 10.3 s |
| 64 | distance (before, idle, earlier run) | 303 ms | 500 ms | 8.7 s | 8.7 s |
| 64 | visible first | 298 ms | 473 ms | 3.55 s | 8.05 s |

A first try with only radius 8 near and no neighbour ring made radius 12 slow (3.1 s at render distance 64), because sections at the edge of the near square waited 250 ms for neighbour columns behind the player; the near square is now 12 chunks plus one ring. Full view stays within noise of the distance order. Steady frames are unchanged (same sections and quads drawn). Windowed `--benchmark` runs are still to do; the founder was using the Dev build.

## GPU occlusion culling (2026-11-18, issue #215 step 2)

RX 6650 XT, D3D12, Ryzen 7 5800X. "On" is GPU culling, "off" is the same build with `MAKO_GPU_CULL=0` (the CPU path from before). Design: [03-architecture.md](03-architecture.md), decision row of 2026-11-18.

### Window: `mako-client --benchmark --no-mobs --far 0 --size 2560x1440`

Config copy with only the render distance changed, 12 s warm-up. Steady FPS from a 20 s series (2 runs each, interleaved), load times from a 5 s series on a quiet PC (4 interleaved pairs at render distance 64).

| Render distance | Build | FPS | 1 % low | GPU per frame | Sections / quads drawn |
|---|---|---|---|---|---|
| 32 | off | 1126 / 1130 | 259 / 259 | 0.84 ms | 3273 / 1.65 M |
| 32 | on | 1327 / 1328 | 308 / 313 | 0.70 ms | 1932 / 0.73 M |
| 64 | off | 470 / 476 (quiet series: 475, 476, 480, 528) | 111 / 111 (115-125) | 2.06-2.10 ms | 11117 / 6.06 M |
| 64 | on | 806 / 823 (quiet series: 821, 828, 829, 838) | 179 / 189 (193-200) | 1.15-1.20 ms | 3513 / 1.67 M |

Render distance 64 load (quiet series, pairs in run order):

| Build | Front view | Full view | Load frame p99 | Worst load frame |
|---|---|---|---|---|
| off | 5.42, 5.20, 6.91, 8.71 s | 9.25, 9.09, 8.70, 9.80 s | 1.6-5.9 ms | 14.3-115.7 ms |
| on | 5.77, 5.29, 5.39, 5.18 s | 10.39, 9.04, 9.05, 9.07 s | 2.3-2.8 ms | 13.9-40.7 ms |

The first "on" run (10.4 s) is the first run after the build; the other three match "off". Two earlier series looked 1-3 s slower with culling on, but other builds and tests were running on the PC then; on the quiet PC there is no load regression. In the 20 s series the terrain lists were sorted every frame during loading; they are now sorted at most every 250 ms while sections arrive.

### Headless: `sandbox::tests::render_distance_load_and_frames` (release, 2560x1440 offscreen, spawn view)

Two runs each. "Still" is the spawn camera, "turning" turns 0.01 rad per frame.

| Render distance | Build | Still FPS | Still GPU | Turning FPS | Turning GPU | Prepare (turning) | Full view | Load frame p99 / worst |
|---|---|---|---|---|---|---|---|---|
| 32 | off | 719 / 717 | 1.39 ms | 1189 / 1185 | 0.81 ms | 344 us | 2.22 / 2.33 s | 4.6 / 9 ms |
| 32 | on | 2217 / 2271 | 0.40 ms | 1712 / 2300 | 0.39 ms | 86-128 us | 2.67 / 2.31 s | 4.0-4.3 / 12-16 ms |
| 64 | off | 352 / 347 | 2.81 ms | 497 / 349 | 1.90 ms | 1.3-2.2 ms | 8.15 / 8.66 s | 13-18 / 40-55 ms |
| 64 | on | 1440 / 1424 | 0.60 ms | 923 / 935 | 0.88 ms | 253-279 us | 7.70 / 7.62 s | 6.9-8.6 / 24-28 ms |

At render distance 64 the still view draws 551 sections and 0.47 M quads instead of 10427 sections and 6.77 M quads.

### Pixels

`MAKO_LOAD_CAPTURE=<folder>` makes the headless test render 12 views (4 directions at spawn, looking down, from 60 blocks up, two views from inside the ground, 4 directions in a cave it finds) with GPU culling, CPU culling, no occlusion culling and GPU frustum culling only, write the PNGs and a diff mask, and check that GPU frames stay the same over odd and even frame counts. At render distance 32 and 64 every view is pixel-identical to no occlusion culling, except the two views from inside the ground: there 66-83 pixels of water differ, because the CPU cave flood still decides translucent sections, and the old CPU path differed in 0.87-1.64 M pixels in the same views (the flood hides visible sections when the camera is inside solid terrain).

Two earlier versions were not pixel-identical: appending draws with atomics made single leaf pixels flicker between frames (up to 40 pixels per frame), and a fixed list order changed which of two coplanar leaf faces at a section border wins (up to 0.26 % of the pixels in the forest benchmark view). Draws now follow the CPU near-to-far order.

### Shader compile time on D3D12

FXC compiled a version with a bitonic sort in workgroup memory in 60-140 s and one workgroup prefix scan in 2.8 s. The final kernels have no workgroup barriers and all culling pipelines compile in about 0.3 s (`cull::tests::cull_shaders_compile_quickly`, release, ignored test).
## Hidden benchmark for testers (issue #292)

Planned flow (the launcher side is not built yet, the server side is live): the launcher starts the same run as `--benchmark` with `Ctrl+Shift+B` on the Play page. The button is hidden in official builds. The scene and settings are fixed so results compare across PCs: the same seed and world, the same camera path, a native resolution pass and a fixed 1920x1080 pass, render distance 32 and 64, culling on. Each run records FPS average, 1 % and 0.1 % lows, p99 and worst frame time, GPU ms and load times.

After the run the launcher shows exactly what will be sent and sends only after the tester presses Send. Nothing is sent without that press. The data is the run results, the GPU name and driver, the CPU name and core count, the RAM size, the OS version, the resolution, the refresh rate, the client version and an optional nickname the tester types. No account name, UUID, token, IP address or hardware ID.

The result goes to `https://api.makoclient.com/v1/result` as JSON. Our server checks every field, stores the result for 90 days and answers with an id. Its code is in the private `Jan1k1/mako-backend` repo. The data handling is described in [05-security.md](05-security.md#benchmark-results).

## Far horizon: exact chunks near, far terrain beyond (2026-11-19, issue #215 step 3)

`mako-client --benchmark --no-mobs --size 2560x1440 --seconds 20 --warmup 20` (round 1: warm-up 12 s), window, RX 6650 XT, D3D12, Ryzen 7 5800X. "Main" is `origin/main` at 513a0d86, everything else is `perf/215-far-horizon`. `eNfM` = `--exact N --far M` (Exact Chunks N, Far Terrain M chunks). Config copy of the founder's options (FOV 110, no VSync). Round 3 and 4 ran on a quiet PC (no cargo or rustc running); rounds 1 and 2 had 2 to 8 compiler processes from other work running, so their load times are slow and noisy. RAM is the peak working set, VRAM the peak dedicated GPU memory of the process. GPU is the GPU time per frame from the timestamp queries; "far" is the far terrain part of it.

| Run | FPS | 1 % low | p99 / worst frame | GPU / far | Radius 8 | Full view | Far 95 % in view | Far settled | RAM / VRAM |
|---|---|---|---|---|---|---|---|---|---|
| main RD 32 | 1314, 1170 | 273, 264 | 3.1-3.6 / 4.9-29 ms | 0.69-0.80 ms | 435-572 ms | 3.07-3.68 s | - | - | 1.0-1.2 GB / 0.95 GB |
| branch RD 32 (far off) | 1328, 1319 | 311, 278 | 3.2-3.3 / 3.4-24 ms | 0.70 ms | 536-843 ms | 3.15-3.54 s | - | - | 1.3 GB / 0.95 GB |
| main RD 64 | 804, 805 | 188, 188 | 5.1 / 6.3-6.7 ms | 1.15-1.23 ms | 416-587 ms | 9.6-11.1 s | - | - | 2.0 GB / 2.3 GB |
| branch RD 64 (far off) | 818 | 193 | 5.0 / 5.7 ms | 1.14 ms | 425-620 ms | 9.6-9.7 s | - | - | 2.0 GB / 2.3 GB |
| e12f1024 | 1687, 1740, 1678 | 350-401 | 2.4-2.6 / 2.9-17.6 ms | 0.54 / 0.04 ms | 336-352 ms | 0.60-0.63 s | 0.46-0.63 s | 0.74-1.10 s | 0.6-0.7 GB / 0.38 GB |
| e16f64 | 1694, 1693, 2016* | 345-383 | 2.4-2.6 / 4.3-9.1 ms | 0.43-0.54 / 0.02-0.03 ms | 506-540 ms | 0.85-0.97 s | 0.42-0.50 s | 0.69-0.81 s | 0.73-0.86 GB / 0.48 GB |
| e16f128 | 1629, 1648, 1676 | 370-379 | 2.5-2.6 / 3.2-6.4 ms | 0.55-0.57 / 0.03 ms | 520-577 ms | 0.88-0.97 s | 0.49-0.58 s | 0.73-0.98 s | 0.68-0.78 GB / 0.48 GB |
| e16f1024 | 1583, 1653, 1628, 1856* | 232-430 | 2.2-2.8 / 2.9-8.4 ms | 0.49-0.58 / 0.03-0.04 ms | 499-556 ms | 0.86-0.93 s | 0.61-0.81 s | 0.87-1.16 s | 0.77-0.88 GB / 0.48 GB |
| e24f1024 | 1418, 1416, 1414 | 317-336 | 2.9-3.1 / 3.5-6.4 ms | 0.64-0.66 / 0.03 ms | 664-732 ms | 1.68-2.13 s | 0.64-0.71 s | 1.26-1.42 s | 0.8-1.05 GB / 0.67 GB |
| e32f1024 | 1223, 1180, 1211, 1200 | 271-287 | 3.4-3.6 / 4.0-7.6 ms | 0.76-0.82 / 0.03-0.04 ms | 648-775 ms | 2.97-3.31 s | 0.62-0.82 s | 1.31-1.56 s | 1.0-1.3 GB / 0.95 GB |

\* The benchmark spawn view is not fixed yet: in some runs the camera ends up a little lower or turned (drawn sections 975 or 703 instead of 677, 7581 instead of 3513 at RD 64), so a few FPS values are from a different view. Compare rows by the drawn quad count in the JSON.

Pass gates from #215 (quiet rounds): radius 8 at Exact 16 is 506-556 ms (gate 0.55 s: at the limit; Exact 12 is 337 ms); 95 % of the far terrain in view after 0.42-0.50 s (far 64, gate 1.0 s) and 0.49-0.58 s (far 128, gate 1.5 s), also 0.61-0.81 s at far 1024; far pass 0.02-0.04 ms GPU (gate 1.0 ms, and going from far 64 to far 1024 adds 0.02 ms); p99 2.2-3.6 ms (gate 8.3 ms); worst frame 2.9-17.6 ms (gate 33 ms). Far terrain uses 4.7-7.9 MB of GPU memory.

Compared with full detail: Exact 16 with far 1024 chunks runs at 1630-1690 FPS against 805-818 FPS at render distance 64 (2.0x, GPU 0.56 instead of 1.15-1.23 ms), shows terrain to 1024 chunks instead of 64, has the full view after 0.87-0.93 s instead of 9.6 s and uses 0.8 GB RAM and 0.48 GB VRAM instead of 2.0 GB and 2.3 GB.

Default Exact Chunks stays 16: it keeps the real-chunk radius that PvP servers send, the full view is ready in under 1 s and FPS is within 3 % of Exact 12. Radius 8 at Exact 16 is right at the 0.55 s gate on a quiet PC; if it proves too slow on weaker PCs, 12 is the fallback (337 ms).

Pixels: the spawn view at render distance 16 with far terrain off is pixel-identical between main and the branch (0 of 3,686,400 pixels differ), so the exact chunks render as before. RD 32 and RD 64 frames are not comparable across runs because of the moving benchmark camera (two runs of the same build differ as much as main against the branch). Horizon views (`--view 0,0,yaw,8,60`, Exact 16, far 1024) show the ocean, mountains and forests to the horizon; the first set showed a seam in snowy biomes (white snow in real chunks, green far terrain), fixed by snow and ice on cold far columns. Turning the camera while far tiles still load was not measured in a turning run.

### Blocky far terrain (2026-11-19, founder feedback "does not look like Minecraft")

The smooth heightfield was replaced by block columns: flat tops at whole block heights, vertical walls with surface, filler and stone bands, Minecraft face shading, 1-block cells right at the exact chunks (Exact Chunks 16), real block textures on 1- and 2-block cells and blocky trees (floating leaf boxes and log trunks near the player, solid leaf-over-log columns further out). Not measured on a GPU yet; the founder stopped local builds and benchmarks. Estimates from the plan and the mesher, to be replaced by a run on the PC:

| Item | Heightfield (measured above) | Blocks (estimate, needs a GPU run) |
|---|---|---|
| Tiles per plan, Exact 16 / far 1024 | about 300 | about 600 (bigger near rings around the 240-block hole) |
| Cells per plan | about 115,000 | about 320,000 (1-block band 36-60 blocks wide, 2-block cells to about 336, 4-block to about 576 blocks) |
| Surface samples per plan | about 1.8 M | about 2.5 M (+40 %, 1 sample per 1-block cell, 4 per 2- and 4-block cell) |
| Drawn primitives | 2 triangles per cell | about 2 quads per cell after merging equal neighbours (tops, walls, crown boxes), 2 triangles each |
| GPU memory | 4.7-7.9 MB | quad buffer about 30 MB reserved at far 1024 (16 bytes per quad), plus a 4-level copy of the block atlas (a few MB) |
| Far pass GPU | 0.02-0.04 ms | expected well under 0.5 ms: about 2-3x the primitives, and textured fragments on the nearest rings only (gate 1.0 ms) |
| Far 95 % in view | 0.61-0.81 s | needs a run; the extra samples are mostly near rings that are queued first in the view cone (gate 1.0 s) |
| p99 / worst frame | 2.2-3.6 / 2.9-17.6 ms | needs a run; uploads stay at 24 tiles per frame (gates 8.3 / 33 ms) |

Exact chunks are drawn after the far terrain with a depth reset, as before, so pixels covered by real chunks do not change; this needs the pixel check on the PC (`--view` spawn at render distance 16 with far off, and the horizon views).

Screenshots without the PC: `mako-client --screenshot out.png --size 1600x900 --scene horizon-seam` (also `horizon-ground`, `horizon-high` (90 blocks up, looking down), `horizon-forest`, `horizon-mountains`, `horizon-ocean`) loads Exact Chunks 16 around a found spot of seed 0, builds far terrain to 512 chunks and saves one frame. The opt-in workflow "Horizon shots" (add the label `horizon-shots` to a pull request) runs them on the self-hosted runner with lavapipe and uploads the PNGs as a 7-day artifact. The runner has lavapipe (Ubuntu 24.04) and a Minecraft 1.8.9 install, so the shots use the real block textures; they are never committed. First run (run 44518796871): seam, ground, forest and ocean views render in about 5 s each; the seam between exact chunks and 1-block far cells is hard to find in the shots.
## Laptop FPS: mob render distance and busy present (2026-11-20)

Founder laptop: AMD Ryzen 5 PRO 5650U with Radeon (RADV Renoir), GNOME Wayland, 1280x720, `--benchmark --seconds 8 --warmup 12`, same fast release build (no LTO) for both columns. The CPU was capped at 2.3 GHz during these runs (`scaling_max_freq`), so CPU numbers are higher than they need to be.

| Build | Drawn fps | Shown per s | 1 % low | Shown p99 | Entity build (CPU) | GPU frame |
|---|---|---|---|---|---|---|
| main | 228-231 | 228-231 | 85-98 | 8.0-9.2 ms | 2.95 ms | 3.48 ms |
| mob render distance only | 312-316 | 80 | 122-143 | 13.5-13.9 ms | 0.59 ms | 3.06 ms |
| mob render distance + wait for busy present | 309-310 | 293 | 111-137 | 6.9-7.1 ms | 0.59 ms | about 3.1 ms |

The entity build phase (named `build: hud` in the frame stats, but it holds all entity, mob, shadow and particle work) spent 2.4 ms per frame in `push_mobs`: about 200 mobs per frame, all past 64 blocks. With the CPU work gone the frame became GPU bound, and the old rule (draw off screen while the present thread is busy) left only 80 of 315 frames on screen. Terrain cutout (leaves) is now the largest GPU cost on this laptop (1.6 of 3.1 ms).


## First real Quick setup run (2026-11-20, #333)

Founder's laptop (Ryzen 5 PRO 5650U, Vega 7, Fedora GNOME Wayland, 60 Hz), release client, the launcher's Quick setup runner driven from a temporary test (no launcher window). The CPU was still capped at 2.3 GHz after a battery phase, so the FPS are lower than normal.

| Step | API | Settings | Present mode | FPS | 1 % low |
| --- | --- | --- | --- | --- | --- |
| 1 | Vulkan | render distance 12, Fancy, smooth lighting max | Mailbox | 253 | 112 |
| 2 | OpenGL | same | Fifo (vsync) | 60 | 45 |
| 3 | Vulkan | render distance 16 | Mailbox | 183 | 61 |

Result: Vulkan, render distance 16 (target 120 = 2× 60 Hz). The whole run took **18 s** including three world starts (about 1–1.5 s each). OpenGL on Wayland only offers Fifo, so it is capped at the refresh rate; that is what a player on OpenGL would get too, so the comparison is fair. The OpenGL run saves no screenshot, so the blank-screen check does not apply to it.

## Laptop FPS at render distance 16 (2026-11-24)

Founder laptop (Ryzen 5 PRO 5650U, Vega 7, GNOME Wayland 60 Hz, Mailbox, AC, `throughput-performance`), `--benchmark --backend vulkan --far 0`, singleplayer benchmark world with mobs. The founder's game was still open in the background (about 17 % GPU). Founder report: "1,000 FPS before, 350 in Quick setup now".

| Build | Settings | Size | FPS | 1 % low | GPU frame |
|---|---|---|---|---|---|
| `77793802` (2026-11-21) | rd 16, Fancy, smooth max | 1280x720 | 393 | 110 | 2.11 ms |
| `65e7f7d5` (2026-11-23), 3 runs | same | 1280x720 | 358-398 | 104-134 | 2.06-2.29 ms |
| same | rd 16, Fast, smooth min | 1280x720 | 514 | 147 | 1.60 ms |
| same | rd 8, Fast, smooth min | 1280x720 | 592 | 136 | 1.36 ms |
| same | rd 8, Fast, smooth min | 1920x1080 | 307-353 | 136-152 | 2.45-2.78 ms |

- No regression between the two builds (393 against 358-398, inside run-to-run noise). Older kept binaries write no `--result` file and were not compared.
- The frame is GPU bound. GPU time at rd 8 Fast goes from 1.36 to 2.78 ms between 720p and 1080p, so pixels cost more than chunks there.
- Heat: in a sampled run the GPU started at 1800 MHz and 95 C, then sat at 99-100 C and 1140-1340 MHz. The APU reads 85-91 C between runs.
- The highest result saved on this laptop is 1,057 FPS (2026-11-18, render distance 2, 1280x720). No saved run near 1,000 FPS at render distance 16 was found.
- Tried: reading the grass overlay texture only where it is used (explicit gradients). One interleaved round at 1080p: rd 16 Fancy 261 before, 247 after; rd 8 Fast 353 before, 345 after. No gain, not kept.
- Quick setup now warms up 3 s instead of 1 s and says how the number was measured.
- `tools/verify.sh` at the founder's own options (render distance 32, 3 s warm-up, no 1.8.9 assets) gives 50 FPS here; a direct comparison gave 43 and 35 for `77793802` against 40 and 37 for this branch, so the low value is not new. The 1000 FPS floor of the script is for the PC. The script read the far terrain draw calls instead of the world draw calls; fixed.

## Speed, memory and loading of 1.8.9 and 1.21.11 (2026-12-27)

Founder laptop (Ryzen 5 PRO 5650U, Vega 7, AC), release builds without AVX2 and PGO, Vulkan inside an invisible gamescope, `tools/perf-compare.py` with three pairs per scene that take turns. `main` is `34cec04a3`, the branch is `d2bae11ef` without its last text fix. Each cell is `main` → branch, the median of the runs.

| Scene | FPS | 1 % low | CPU per frame | GPU per frame | Memory | GPU memory |
|---|---|---|---|---|---|---|
| 1920x1080, 16 chunks | 284 → 318 | 151 → 169 | 3.00 → 1.78 ms | 3.22 → 2.86 ms | 495 → 342 MB | 413 → 349 MB |
| 640x360, 24 chunks | 446 → 505 | 180 → 180 | 3.50 → 1.79 ms | 1.94 → 1.69 ms | 601 → 425 MB | 590 → 543 MB |
| 640x360, 8 chunks, Fast, two cores | 1046 → 1737 | 269 → 441 | 1.32 → 0.57 ms | 0.57 → 0.32 ms | 277 → 242 MB | 293 → 187 MB |
| 1280x720, 8 chunks with mobs | 648 → 722 | 245 → 251 | 2.31 → 1.45 ms | 1.36 → 1.19 ms | 444 → 343 MB | 304 → 197 MB |
| 1280x720, 8 chunks and 128 of far terrain | 186 → 249 | 109 → 145 | 15.32 → 12.06 ms | 4.93 → 3.66 ms | 488 → 386 MB | 382 → 272 MB |
| 1.21.11, flat world over TCP, 1280x720 | 982 → 1013 | 180 → 301 | 1.73 → 1.15 ms | 0.73 → 0.70 ms | 512 → 434 MB | 377 → 312 MB |

- Loading at 16 chunks: first frame 378 → 282 ms, the view in front of the player 1332 → 874 ms. The time to the full view was 34 % longer in one series and 16 % shorter in another, so nothing can be said about it.
- 1 % lows at 24 chunks did not change.
- Each part with its own switch, off against on: `MAKO_UPLOAD_RING` front view 28 % sooner; `MAKO_LOD_BACKFACE` far terrain +7 % FPS; `MAKO_TILE_HELPER` p99 frame while loading -21 %; `MAKO_PAGE_TIDY` p99 frame -12 %, but the first 8 chunks came later in the same series; `MAKO_ENTITY_CULL` peak memory -4 %. `MAKO_UI_RETAIN`, `MAKO_V774_BOXES`, `MAKO_MESH_THREADS` and `MAKO_READ_AHEAD` made no difference beyond the noise. `MAKO_ENTITY_RECORDS` and `MAKO_MEM_TRIM` came out 3 to 4 % (15 MB) higher in memory, which is near the noise of that number.
- Not measured: dedicated graphics cards, Windows, macOS, AMD processors with two chiplets, mice above 1000 Hz, VSync at 144 Hz.

## Kept terrain, unchanged sections and singleplayer ticks (2026-12-28)

Founder laptop (Ryzen 5 PRO 5650U, Vega 7, AC), release builds without AVX2 and PGO, Vulkan inside an invisible gamescope, `tools/perf-compare.py`, runs that take turns. `main` is `a3f293126` (what #1040 merged), the branch is `bd8987516`. Each cell is `main` → branch, the median of the runs.

| Scene | Pairs | FPS | 1 % low | CPU per frame | GPU per frame | GPU memory |
|---|---|---|---|---|---|---|
| 1920x1080, 16 chunks, standing still | 3 | 328 → 536 | 171 → 182 | 1.77 → 1.55 ms | 2.79 → 1.70 ms | 348 → 372 MB |
| the same again, shorter runs | 8 | 317 → 523 | 167 → 186 | 1.85 → 1.60 ms | 2.95 → 1.68 ms | 348 → 372 MB |
| 1920x1080, 16 chunks, turning | 3 | 319 → 324 | 165 → 172 | 1.85 → 1.70 ms | 2.87 → 2.84 ms | 348 → 348 MB |
| 1280x720, 8 chunks with mobs | 8 | 759 → 755 | 274 → 277 | 1.44 → 1.43 ms | 1.16 → 1.17 ms | 196 → 196 MB |
| 640x360, 8 chunks, Fast, two cores | 3 | 1669 → 1639 | 512 → 513 | 0.58 → 0.58 ms | 0.34 → 0.34 ms | 189 → 188 MB |
| 1.21.11, flat world over TCP, 1280x720 | 6 | 1074 → 1092 | 336 → 342 | 1.16 → 1.14 ms | 0.68 → 0.67 ms | 218 → 218 MB |

- Only the first two rows differ by more than the noise, and there the slowest frames (0.1 % low) did not change: 153 → 151 and 152 → 158 FPS. They are the frames that draw the terrain anew.
- The kept picture costs 24 MB of graphics memory at 1920x1080 and gives it back three seconds after its last use.
- In a flat 1.21.11 world the trial leaves the picture out, because copying it takes longer than drawing that world. Without the trial it cost 14 % of the FPS there (1125 → 972, quick build).
- Loading 16 chunks, ten pairs: no difference in the medians (first frame 441 → 431 ms, full view 1038 → 931 ms). The full view took 871 to 2806 ms on `main` and 872 to 950 ms on the branch, but while standing still in the first scene both sides had runs of 2.5 to 3.9 s, so nothing can be said about it.
- Singleplayer ticks at render distance 16, quick builds (`opt-level` 2): mean 0.20 → 0.12 ms, p99 3.1 → 1.8 ms.
- Mouse at 8000 Hz with a limit of 240 FPS on a Windows CI runner: the main loop woke up 4,800 times a second, now 430 times (run 52190020365).
- Not measured: dedicated graphics cards, macOS, the mouse on a real Windows PC.
