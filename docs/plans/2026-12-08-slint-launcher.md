# Slint launcher

Founder decision 2026-12-08: the launcher UI moves from the Tauri webview (HTML, CSS, JavaScript) to [Slint](https://slint.dev), so the whole product is pure Rust. This plan replaces `crates/mako-launcher` (Tauri 2) and `launcher/` (about 7,800 lines of web UI) step by step. The Tauri launcher keeps working and keeps getting releases until the Slint launcher reaches parity.

## Goal

- Every feature of today's launcher, with the same look: Play (scene, play button, version picker, account menu), sign-in and accounts, beta gate, Mods, Packs, Servers, Settings (side menu, one page per section), import, Quick setup, game files download, update pill and dialogs, crash dialog, info tips.
- Windows and Linux (X11 and Wayland) from the first build. macOS keeps compiling.
- Installed 0.1.x launchers update to the Slint build through their old Tauri updater, with no manual step for players.
- No webview, no JavaScript, no WebView2 or WebKitGTK at runtime.

## License

Slint is licensed `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`. We use it under **GPL-3.0-only**, which is the license of this workspace, so the combined program stays GPL-3.0-only and no extra attribution or royalty terms apply. The royalty-free and commercial options are not used.

`cargo deny` allows a license expression when one of its options is allowed. `GPL-3.0-only` is not in the general allow list, and it stays out of it: the exception is added per crate in `deny.toml` (`[[licenses.exceptions]]`) for the Slint crates only (`slint`, `slint-build`, `slint-macros`, `i-slint-*`), in the PR that first adds Slint. Every other new dependency must still use a permissive license.

## Technical choices

| Topic | Choice | Why |
| --- | --- | --- |
| UI toolkit | `slint` 1.19, `.slint` files compiled by `slint-build` in `build.rs` | Compile-time checked UI, no runtime parser, good tooling |
| Backend | `backend-winit` (X11 and Wayland) | Same window library as the game; no Qt (`default-features = false`) |
| Renderer | `renderer-femtovg` (OpenGL) with `renderer-software` as fallback | Femtovg is GPU-drawn and small; the software renderer works where OpenGL fails and draws headless screenshots. Skia is not used: its build downloads large prebuilt binaries |
| Threads | Slint event loop on the main thread; backend work on worker threads and the existing tokio runtime; results go back with `slint::Weak::upgrade_in_event_loop` | The UI never blocks on network or disk |
| Window | `no-frame: true`, own title bar; drag, resize, minimize and maximize through `slint::winit_030::WinitWindowAccessor` (`drag_window`, `drag_resize_window`) | Same frameless look as today |
| Fonts | Tektur (brand) and Poppins as TTF files under `launcher/assets/fonts/`, imported in `.slint` | Slint does not read `woff2`. Both are OFL; Tektur has no reserved font name, the TTF is taken from the upstream repository |
| Images | Existing PNG art and `launcher/assets/mark.svg`, loaded with `@image-url` (embedded at build time) | No runtime files; SVG is supported |
| Palette | One `Theme` global in `ui/theme.slint` with the values of `launcher/style.css` (`--bg #07090d`, `--surface #0e1116`, `--accent #0772fe` and the rest) | One place for colours, sizes and fonts |
| Data paths | Same folders as Tauri: identifier `eu.makomc.launcher` under `dirs::config_dir()`, logs under `dirs::data_local_dir()` (Windows, Linux) and `~/Library/Logs` (macOS), same keychain service names | Updated players keep accounts, preferences, mods and logs |
| Updater | Own small module on crates we already use (`reqwest` 0.13 with native TLS, `minisign-verify`, `semver`) | See "Updater" below |
| Single instance | Own small module on `interprocess` (local sockets, `0BSD OR Apache-2.0`) | See "Single instance" below |
| Packaging | `cargo-packager` (MIT OR Apache-2.0) as a build tool for the NSIS installer and the AppImage, if its output passes the install check below; otherwise our own NSIS script and `appimagetool` | One maintained tool for both platforms; it is a build tool, not a dependency of the program |
| Screenshots | `mako-launcher-slint --screenshot out.png --page <page> [--state <fixture>]` renders one page headless with the software renderer at 1180 x 780 and saves a PNG | CI makes screenshots without a display and without opening windows on the founder's PC |

## Crates

1. **`mako-launcher-core`** (new library). All backend modules move here from `crates/mako-launcher/src/` without logic changes: account, keychain, beta, import, process, client log, crash, download, delta, update state, preferences, versions, version art, mods, packs, servers, roster, link, peakstone, quick setup, appimage env, client binary. Only `process.rs` and `update.rs` use Tauri today (window handle, async runtime, event emitter, updater plugin types). They get small traits (`WindowControl`, `UpdateEvents`) that each binary implements. The Tauri launcher then depends on the core crate and behaves exactly as before.
2. **`mako-launcher-slint`** (new binary, `mako-launcher-slint` during development). Slint UI, `.slint` files in `crates/mako-launcher-slint/ui/`, one Rust module per page that wires callbacks to the core crate.
3. At the switch the Slint binary becomes `mako-launcher` (the executable keeps the name `mako-launcher(.exe)`, because shortcuts, the delta file list and the old updater expect it), and the Tauri crate, `launcher/*.html|css|js` and the Tauri tools are deleted.

## Updater

`tauri-plugin-updater` is replaced by `mako-launcher-core::update_feed`.

- **Why not an existing updater crate.** `cargo-packager-updater` 0.2.3 (MIT/Apache) is the only crate that reads the same `latest.json` and minisign format. It has had no release since 2025-07, needs a new `format` field in every platform entry, pulls a second `reqwest` (0.12) and `thiserror` 1, and panics if the installer cannot start. `self_update` and Velopack use other feed formats. The work the plugin did for us is small (fetch, compare, download, verify, start the installer or replace the AppImage), the crates for each part are already in the tree, and the delta updater (`delta.rs`) already does the harder part with the same keys. So we write the glue ourselves.
- **Same feed.** `https://updates.makoclient.com/<channel>/latest.json?target=…&arch=…&current_version=…`, same JSON schema, same platform keys (`windows-x86_64-nsis`, `windows-x86_64`, `linux-x86_64-appimage`, `linux-x86_64`, and the arm keys), same `files` object for delta updates, same Stable to Experimental fallback order (`Settings::endpoints_for`).
- **Same signatures.** The `signature` field is the base64 text of a minisign signature, as `cargo tauri signer sign` writes it. The public keys compiled in through `MAKO_UPDATE_PUBKEY` do not change (Windows and Linux keep their own keys). Verification uses `minisign-verify` like `delta.rs`. A version that is not newer than the running one is ignored, so a forged manifest cannot force a downgrade.
- **Install.** Windows: run the downloaded NSIS installer with the same passive arguments the plugin used, then exit. Linux: write the new AppImage next to `$APPIMAGE`, keep the old file mode, and rename it over the old file (one atomic rename), then restart. The delta path is unchanged.
- **Install type without the Tauri stamp.** The Tauri bundler stamps the bundle type into the binary. The Slint launcher detects it at runtime instead: a Windows NSIS install has `uninstall.exe` beside `mako-launcher.exe`; an AppImage has `$APPIMAGE` pointing at a file. Portable and dev installs have neither and only show "Version X is available". `tools/release-files.mjs --nsis-main` (the stamp) is not used for Slint builds.
- **Tests.** Port the `update::tests` and `delta::tests` cases; add manifest tests (bad signature, other key, lower version, missing platform, plain http refused) against a local server, and a two-build AppImage test like `tools/test-launcher-updates.py` (A to B, tampered and forged builds rejected) that runs in CI.

### Handover from 0.1.x (Tauri) to the Slint build

The first Slint release is **0.2.0**. Installed 0.1.x launchers find it with their own, already shipped updater code, so the new release must look exactly like a Tauri release to them:

1. `latest.json` keeps its schema and keys. The Slint installer and AppImage are signed with the same private keys (Windows key on the founder's PC, `MAKO_LINUX_UPDATE_KEY` in the `linux-release` environment), in the same base64 minisign format.
2. **Windows, delta path (tried first by 0.1.x).** The signed `files-windows-x86_64.json` lists every installed file of the Slint build (`mako-launcher.exe`, `mako-client.exe`, and any new file). The old launcher's helper swaps them and starts the new `mako-launcher.exe`. The Slint launcher runs the same delta start protocol (`starting`, then confirm once the window has shown its state), so if it fails to start, the next start rolls back to the old Tauri files. Nothing is left from the webview: Tauri embeds the web UI in the executable.
3. **Windows, full installer path (fallback).** The old plugin downloads the Slint NSIS installer, checks its signature and runs it with its passive arguments. The new installer must: install into the same folder (`%LOCALAPPDATA%\Mako Launcher`, per user), use the same uninstall registry entry, Start menu and desktop shortcuts and the hooks in `crates/mako-launcher/windows/installer-hooks.nsh`, accept the arguments the 2.14 plugin passes and start the launcher afterwards, and write `uninstall.exe`. The packaging PR checks this on a real 0.1.x install before release; if `cargo-packager` cannot match it, we write our own NSIS script.
4. **Linux.** The old plugin downloads the `linux-x86_64-appimage` URL, verifies it and replaces the file at `$APPIMAGE`. The Slint AppImage is a drop-in file: same name pattern, runs from any path, keeps the AppImage environment strip before it starts the client (`appimage_env.rs`).
5. **Rollout.** 0.2.0 goes to the Experimental channel first. One real 0.1.35 on Windows updates to it, then Stable gets the same files (decision of 2026-12-30: Mako is in beta, the release is the test). The last Tauri release stays the fallback: if the Slint build is bad, the Tauri source is released again under a higher number (for example 0.2.2), which both updaters accept, as in "Rollback" in [launcher.md](../launcher.md).
6. **Windows test gate.** The GitHub-hosted Windows runner is blocked by billing and the founder's PC must stay free, so the Windows handover (delta and full installer, 0.1.x to 0.2.0 to 0.2.1) is tested once on the PC when the founder allows it, or on a Windows cloud machine, before the Stable release. This is a release gate, not optional.

## Single instance

`tauri-plugin-single-instance` only focuses the existing window today (it ignores the arguments). The replacement, `mako-launcher-core::single_instance`:

- The first launcher listens on a local socket named after the user (`interprocess`: a named pipe on Windows, an abstract socket on Linux, a socket file in the runtime folder on macOS).
- A second launcher connects, sends `show`, and exits. The first one shows its window again (also when it was closed during play) and brings it to the front.
- If the name is taken but nobody answers (crashed launcher), the new launcher takes over the name.
- The delta helper (`--mako-delta-helper`) runs before the check, as today.
- Tests: two instances in one test process, a stale socket, and a helper start.

## Closing the window during play

`process.rs` `close_until_exit` destroys the window while the game runs to free RAM. The Slint launcher hides its window; with the winit backend this destroys the native window and its OpenGL context, and the event loop keeps running (`run_event_loop_until_quit`). The window is shown again when the game exits or a second instance asks. The PR that adds this measures the launcher's RAM while the game runs on Windows and Linux and writes the numbers in [launcher.md](../launcher.md).

## Pages and pull requests

One pull request per row. Each UI pull request has screenshots from the `--screenshot` mode next to screenshots of the web launcher (`node tools/serve.mjs launcher 4322`, URL `?update=idle`, same states), and is merged only when it does not look worse.

| # | Pull request | Contents |
| --- | --- | --- |
| 1 | Plan | This document and the decision row |
| 2 | Core crate | Move the backend into `mako-launcher-core`; the Tauri launcher uses it; no behaviour change |
| 3 | Updater and single instance | `update_feed` and `single_instance` in the core crate with tests; the Tauri launcher keeps its plugins |
| 4 | Slint shell | `mako-launcher-slint`: window, title bar, theme, fonts, logo, top navigation, footer with version, screenshot mode, CI build and screenshot artifact, `deny.toml` exceptions |
| 5 | Play | Animated night scene, play split button with version picker, launch, stop, running state, close during play, safe mode notice |
| 6 | Accounts | Sign-in (system browser), account menu, several accounts, switch and remove, beta gate, owner gate |
| 7 | Game files | Download and progress of the 1.8.9 files, errors, cancel |
| 8 | Settings | Side menu and one page per section, info tips, all preferences |
| 9 | Mods and Packs | Mods page and Packs page with icons, install, remove, own mods |
| 10 | Servers | Saved servers, add, edit, remove, ping |
| 11 | Import and Quick setup | Import detect, preview, apply, undo; Quick setup run and result |
| 12 | Updates and crashes | Update pill with all states, update dialogs, crash dialog and report |
| 13 | Packaging | Binary renamed to `mako-launcher`; NSIS installer and AppImage; release scripts and workflows; handover tests; Experimental release 0.2.0. Built, not released: see "Slint launcher: packaging" in [launcher.md](../launcher.md) |
| 14 | Remove Tauri | After Stable runs the Slint build: delete the Tauri crate, `launcher/` web code and Tauri tools; update `AGENTS.md`, [03-architecture.md](../03-architecture.md), [launcher.md](../launcher.md), `THIRD_PARTY_NOTICES.md` |

Rows 5 to 12 can be built in parallel once row 4 is merged; each touches its own `.slint` and Rust page module. If the draft home page redesign (#116) is merged first, row 5 ports that design.

## Row 13 notes (2026-12-14)

- The executable name is switched at packaging time (`tools/package-launcher-slint.py` installs `mako-launcher-slint` as `mako-launcher(.exe)`), because the Tauri crate still owns that binary name. Row 14 renames the `[[bin]]`.
- `cargo-packager` was not used: its NSIS and AppImage output cannot be compared with the Tauri installer without a Windows machine, so the installer is our own NSIS script (`crates/mako-launcher-slint/packaging/windows/installer.nsi`) and the AppImage is made with `appimagetool`.
- Built and checked on Linux: the NSIS script compiles, the zip, installer and AppDir have the right file sets (tool tests). Still open before 0.2.0, all on real hardware: the Windows handover gate (0.1.x full installer and delta to Slint, then Slint to Slint), the AppImage on a clean machine and its replace of a 0.1.x AppImage, signing with the real keys, and the size of the first Slint exe against the 25 MiB delta limit.

## Done

The Slint launcher has every feature listed in "Goal", is packaged for Windows (NSIS, portable zip) and Linux (AppImage), 0.1.x installs updated to it through their old updater on both platforms, and the docs describe the Slint launcher only.
