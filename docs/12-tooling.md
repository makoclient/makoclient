# Tooling and optimization

We use modern Rust: stable 1.96+, edition 2024, Cargo resolver 3. Rule: measure first (benchmark, profiler), then optimize.

## Already in use

| Tool | Why |
| --- | --- |
| Edition 2024, resolver 3 | Newest language and dependency rules |
| `wgpu` 30, `winit` 0.30 | Modern GPU and window stack (Vulkan, DX12, Metal) |
| `cargo clippy -D warnings`, `cargo fmt` | Code quality in CI |
| `cargo-deny` | Licenses and known vulnerabilities |
| `Swatinem/rust-cache` | Faster CI |
| `#![forbid(unsafe_code)]` (workspace lint) | Memory safety, security pitch |
| `cargo-nextest` (CI) | Faster test runs |
| `cargo-machete` (CI) | Fails on unused dependencies |
| Windows cross-check (CI) | The `windows-cross` job checks the whole workspace for `x86_64-pc-windows-gnu` with clippy on the Linux runner. `tools/mingw-w64.sh` puts mingw-w64 on `PATH` without root. Locally: `rustup target add x86_64-pc-windows-gnu`, then `PATH="$(tools/mingw-w64.sh):$PATH" cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu` |
| `mimalloc` | Global allocator in `mako-client` (benchmark it once `mako-bench` exists) |
| `profiling` + Tracy | `cargo run -p mako-client --features tracy,dev --profile profiling`, then connect the Tracy app. Off by default, zero cost. |
| `divan` | `cargo bench -p mako-protocol` (VarInt, frame encode/decode) |
| Release profile | `lto = "fat"`, `codegen-units = 1`, `panic = "abort"` |
| `profiling` profile | Release speed + line tables for `samply` and Tracy |
| Scene shots (CI) | `gh workflow run scene-shots.yml --ref <branch> -f scenes="objects-maps mobs-big"` renders offline `--screenshot --scene` views on the Proxmox runner with lavapipe and uploads them as an artifact. Use it instead of a game window on a founder machine. Without 1.8.9 assets on the runner, block and mob textures are the checker atlas |
| Render bench (CI) | Add the `render-bench` label to a pull request (or `gh workflow run render-bench.yml --ref <branch> -f base=main` once the file is on `main`). Runs `mako-bench` on the hills and caves scenes for the base and the head under Xvfb with lavapipe and posts a table: FPS, frame time, GPU pass times, draws, draw calls, visible sections, quads. Draw counts are exact; times are software Vulkan, not a real GPU |
| Dev profile | Dependencies and `mako-integrated-server` build with `opt-level = 2`, so singleplayer runs at real speed in dev builds and its time-budget tests measure optimized code |

## Add next (cheap, low risk)

| Tool | What it gives | Where |
| --- | --- | --- |
| [`cargo-nextest`](https://nexte.st/) | Faster, cleaner test runs | Local (CI already uses it) |
| [`bacon`](https://dystroy.org/bacon/) | Background `check`/`clippy` while coding | Local |
| [`samply`](https://github.com/mstange/samply) | Sampling profiler for Windows, Linux, macOS, opens in Firefox Profiler | Find slow code |
| [Tracy](https://github.com/wolfpld/tracy) via `tracy-client` / `profiling` crate | Frame-by-frame profiler (CPU + GPU zones) | Frame spikes, 1 % lows |
| [`mimalloc`](https://crates.io/crates/mimalloc) | Faster allocator for the client binary | Client `main.rs`, keep only if the benchmark improves |
| `foldhash` / `rustc-hash` | Faster hashing for hot maps (chunks, entities) | Core, render |
| [`divan`](https://crates.io/crates/divan) | Small, fast micro-benchmarks | Packet decode, meshing, physics |
| [`cargo-machete`](https://github.com/bnjbvr/cargo-machete) | Finds unused dependencies | CI |
| `rayon` | Parallel chunk meshing and lighting | Render |

## Faster builds

| Tool | Status | Notes |
| --- | --- | --- |
| `rust-lld` | Stable | Default linker on x86-64 Linux since Rust 1.90. On Windows use it with the MSVC toolchain. |
| [Wild](https://github.com/davidlattimore/wild) | Fast, young | Rust linker focused on incremental link speed; on the official 2026 fast-builds roadmap. Linux dev builds. |
| [mold](https://github.com/rui314/mold) | Mature | Very fast Linux linker if Wild causes problems. |
| `sccache` | Mature | Shared compile cache between machines and CI. |
| Cranelift backend | Nightly | Faster debug builds; gains still modest, some features missing. Try later. |
| Parallel front end (`-Zthreads`) | Nightly | Try later. |

Sources: [Rust 2026 fast builds roadmap](https://rust-lang.github.io/rust-project-goals/2026/roadmap-fast-builds.html), [cg_clif performance goal](https://rust-lang.github.io/rust-project-goals/2026/improve-cg_clif-performance.html).

## Release builds (maximum speed for players)

| Step | Gain | Notes |
| --- | --- | --- |
| `lto = "fat"`, `codegen-units = 1`, `panic = "abort"` | Smaller, faster binary | Release profile only |
| `-C target-cpu=x86-64-v3` build + normal x86-64 fallback | AVX2 on modern CPUs | **Done (code), not yet measured.** `tools/build-client-fast.py --v3` writes `mako-client-v3` next to `mako-client`; the launcher (`crates/mako-launcher/src/client_binary.rs`) starts it when the CPU has every v3 feature (AVX2, BMI1/2, FMA, F16C, LZCNT, MOVBE and the v2 set), else the normal one. Both files ship in the Windows installer, the delta update list and the Linux AppImage. ARM builds are unchanged. Rust never fuses `a * b + c` on its own, so game maths stays bit for bit; run `mako-difftest` on a v3 build before the first release |
| PGO with [`cargo-pgo`](https://github.com/Kobzol/cargo-pgo) | Often 5–15 % | **Done (workflow), training untested.** `tools/build-client-fast.py --pgo` builds an instrumented client, trains it with two `--benchmark` runs (render distance 8 fast and 16 fancy), then builds the final files from the merged profile. CI has no GPU: Linux trains on lavapipe under Xvfb, Windows on the runner software D3D12 adapter. Neither was run yet, the first `Dev build` run decides. The profile covers singleplayer rendering and the integrated server, not network packet decode. Check every scene, PGO can slow some paths |
| BOLT (Linux) | Extra few % | After PGO; experimental |

Switches: the `Dev build` workflow (`v3` and `pgo` inputs, both on by default) builds the Windows Dev installer and a Linux AppImage. `tools/package-launcher-windows.ps1` takes `-V3` and `-Pgo`, `tools/package-launcher-linux.sh` takes `--v3` and `--pgo` (both off by default). `release-linux.yml` reads its inputs, or for a published release the repository variables `MAKO_RELEASE_V3` and `MAKO_RELEASE_PGO`, so an official release gets them only after the founder confirms the Dev build.

Fast Dev build for UI checks: the `Dev build (fast)` workflow (`dev-build-fast.yml`, manual start only) runs on the self-hosted Proxmox runner `proxmox-dev-build` (LXC 110 `mako-runner`, label `mako-dev-build`, service `actions.runner.makoclient-makoclient.proxmox-dev-build`). `tools/package-launcher-windows-cross.sh` cross-compiles the Windows x64 Dev installer on Linux (`x86_64-pc-windows-gnu`, mingw-w64 from `tools/mingw-w64.sh`, NSIS `makensis`, Tauri's experimental cross bundling). The release profile there has no LTO, 16 codegen units and incremental builds, and the target folder stays in `~/.cache/mako/target-dev-windows` on the runner, so a launcher-only change rebuilds in a few minutes (first cold build about 5 minutes on 8 cores). The game in this installer is slower than in the `Dev build` one, so FPS checks use that one. The repository requires approval before workflows of outside contributors run, and no workflow that pull requests trigger uses the `mako-dev-build` label.

## Code rules for speed

- No allocation per frame or per packet in hot paths; reuse buffers.
- Data-oriented layouts (arrays of plain structs, `bytemuck`), `glam` SIMD math.
- GPU: few draw calls (big buffers, indirect draws, texture arrays), no CPU stalls on GPU reads.
- Every optimization comes with a before/after number from `mako-bench`.

## Cloud sessions

`tools/cloud-setup.sh` runs as a SessionStart hook from the maintainer's local agent settings (not in the repo) only when `CLAUDE_CODE_REMOTE=true`. On the founder's PC and laptop it does nothing.

It installs, only when missing:

- apt: build-essential, pkg-config, clang, curl, ca-certificates, xz-utils, and the Tauri and audio dev libraries (GTK 3, WebKitGTK 4.1, OpenSSL, libxdo, Ayatana AppIndicator, librsvg, xkbcommon, Wayland, ALSA). The Ubuntu mirrors are read over HTTPS through `HTTPS_PROXY`, because the cloud proxy does not serve plain HTTP. The system apt sources are not changed.
- JDK 21 (headless) if `java` is missing or below 17.
- Rust via rustup. `rustup update stable` keeps the toolchain on the latest stable, like CI (the container image can ship an older one), plus rustfmt and clippy.
- Node 22 into `~/.local/node22` if `node` is missing or below 22.
- cargo-binstall, then cargo-nextest, cargo-deny and cargo-machete. Prebuilt binaries when the GitHub API is reachable; otherwise binstall compiles them with `cargo install --locked` (about 3 minutes).
- Crates via `cargo fetch --locked`.

It also sets `CARGO_PROFILE_DEV_DEBUG=0` for the session. It never accepts the Minecraft EULA and never sets `MAKO_ACCEPT_EULA`.

Run tests in a cloud session:

- One crate: `cargo nextest run -p <crate>`.
- Whole workspace: `cargo nextest run --workspace --no-tests=pass` (allowed in the cloud, not on the founder's PC).

The cloud network access must allow:

- crates.io, index.crates.io, static.crates.io, static.rust-lang.org, sh.rustup.rs, github.com, objects.githubusercontent.com, release-assets.githubusercontent.com, the Ubuntu apt mirrors, nodejs.org.
- Optional: api.github.com. Without it cargo-binstall cannot find prebuilt binaries and compiles the tools instead.
- For tests that need Mojang files, PaperMC or Modrinth (oracle, anticheat server): piston-data.mojang.com, piston-meta.mojang.com, resources.download.minecraft.net, api.papermc.io, fill-data.papermc.io, cdn.modrinth.com.

Set this in claude.ai, environment settings: "Full" access or a custom allowlist.
