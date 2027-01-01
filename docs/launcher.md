# Launcher foundation

## Goal

Ship a polished first Tauri desktop launcher on the launcher branch, with real client launching and local preferences. Microsoft sign-in, online-mode servers, downloads, updates, mods and cosmetics remain separate milestones.

## Plan

1. Add the Tauri workspace binary and a local-only command surface.
2. Build the Play, Servers and Settings screens using the Mako palette, local Poppins fonts and our own ocean artwork.
3. Persist player name, display preferences and server entries. Validate inputs in Rust.
4. Launch the sibling `mako-client` executable without a shell, prevent duplicate launches, track exits and support stopping the client.
5. Test preference validation/persistence and the child-process lifecycle. Verify the rendered UI and native launch flow, then run workspace checks and push the branch.

## Implemented

- Native Tauri launcher with Play, Servers and Settings screens over our own full-window 4K pixel-art ocean, local Poppins fonts and original SVG icons.
- Direct main-menu/offline-server launches with validated arguments and a sibling executable; no shell or downloads.
- Saved profiles, server add/edit/remove and checker textures.
- Process monitoring, duplicate-launch prevention within the launcher, stop/restart, exit reporting and a bounded client log viewer.
- Main-window-only command permissions and a local-resource content security policy.

![Native launcher Play screen](images/launcher-play.png)

## Foundation validation: 2026-11-10

- `cargo fmt --all --check` passes.
- `cargo clippy --all-targets -- -D warnings` passes.
- `cargo test --workspace`: 213 passed; two ignored (the existing local Minecraft asset test and a child-process fixture invoked by lifecycle tests).
- Native client and launcher builds pass.
- Windows and Linux CI build, lint and test steps pass for the implementation commit: [CI run](https://github.com/Jan1k1/mako-client/actions/runs/42787888615).
- `cargo machete` finds no unused dependencies.
- `cargo deny check`: advisories, licenses, bans and sources pass. Its existing unused `BSL-1.0` allowance produces a warning.
- JavaScript syntax checks pass. Browser interaction checks cover navigation, dialogs, settings, server add/edit, safe text rendering, 860px/480px layouts and no external requests or script errors.
- `python tools/test-launcher.py --backend wayland` passes.
- `python tools/test-launcher.py --backend x11` passes, with the client also forced onto X11 via XWayland.
- Each native test saves and reloads preferences across launcher restart, adds/edits/removes a server, rejects invalid settings/addresses, launches the real client against an isolated protocol-47 fixture, observes login and movement packets, rejects a duplicate launch, verifies disconnect status and client log output, and launches/stops the demo.
- The native test found and now guards against a regression where saving settings left Add server disabled. Its temporary-profile cleanup waits for WebKit's final cache writes.

The fixture validates the launcher-to-client flow; it is not a vanilla differential or anticheat test. Microsoft sign-in, online-mode servers, downloads, signed updates, mods and cosmetics remain future work. Closing the launcher leaves the game process running; process tracking is limited to the current launcher session.


## GNOME install and game integration: 2026-11-10

- Merged the game work from `origin/main` at `29ee937` into the launcher branch, retaining entity tracking, knockback/explosions, physics corrections and 22 recorded movement/packet scenarios.
- `python tools/install-launcher.py` installs both binaries into `~/.local/lib/mako-client`, plus the desktop entry and Mako icon. The launcher resolves its game executable beside itself, so Play uses this newly built game rather than an old build directory.
- Enabled the GTK application ID matching `eu.makomc.launcher.desktop` for GNOME application/window matching.
- The installed, stripped binaries pass the full native launch flow on Wayland and X11, including actual client login/movement against the test fixture, demo start/stop and preference persistence.
- The installed desktop entry passes `desktop-file-validate`; GIO discovers and launches Mako Launcher, the icon theme resolves its icon, and the launched process registers the expected GTK application ID.
- The combined workspace passes build, formatting, Clippy and 226 tests (two intentional skips). Dependency/license/advisory checks pass with the pre-existing unused `BSL-1.0` allowance warning.


## Original Feather-inspired visual refresh: 2026-11-10

The launcher now uses a persistent icon rail, a full-window blurred version of our own ocean artwork, crisp dark panels, a prominent full-width Mako-blue launch action, saved-server shortcuts and a separate build-information panel. The existing game-launch, profile, server and log controls remain functional.

Validation: the combined workspace passes formatting, Clippy and all 226 tests. The installed application passes native Wayland and X11 tests; Wayland exercises the new quick-join shortcut and X11 exercises the server-list join path. Browser checks cover navigation, dialogs, safe server-name rendering, settings, narrow layouts, and no external requests or script errors. Native screenshots wait for short UI transitions to finish.


## Closer historical launcher layout: 2026-11-10

Replaced the dashboard-style headings, generic helper copy, development/version badges, fake initials avatar and decorative pills with a shallow header, plain player control, underlined version/destination row, split launch button and flat settings rows. Version naming is now “Minecraft 1.8.9”; the default destination is “Main menu,” matching the current game. The artwork panel uses only original Mako assets and a factual changelog.

The native fixture now checks that server disconnection keeps the game process alive at its own disconnect menu. The game records that reason in the client log. The fixture then terminates only the client matching its unique server address to verify unexpected-exit reporting before testing a new main-menu launch/stop. WebDriver startup waits for both the proxy and native driver endpoints to avoid a connection-refused race.

Validation: formatting, Clippy and all 251 workspace tests pass (two intentional skips). Browser interactions pass at 1180, 860 and 480 px without external requests or script errors. The installed GNOME app passes native Wayland and X11 tests, including real client login/movement, disconnect logging while the game stays open, forced unexpected exit, restart and preference persistence.


## Top-bar layout and frameless window: 2026-11-10

The founder found the icon-rail version dated and the launch action too low. The launcher now has a frameless window with our own top bar (brand, **Play · Servers · Settings** tabs, player chip, minimize/maximize/close), solid dark panels, and a Play page that opens with a banner card of our ocean artwork. “Launch” and the destination picker sit at the top-left of the banner, at about 28% of the window height instead of about 62%. Running and error states use a strip on the banner's bottom edge, so the launch controls never move. Servers is a card grid with a full-width “Join” per card; Settings uses panel rows with switches and a side card of real version facts. Toasts appear under the top bar and do not take clicks.

The window sets `decorations: false`. The top bar is the Tauri drag region and the capability file adds only the drag, minimize, maximize and close window permissions. The old full-window backdrop image was removed.

Validation: formatting, Clippy and all 288 workspace tests pass (two intentional skips). The native Wayland and X11 tests pass with the frameless window, including real client login/movement, exit/log reporting, restart and preference persistence. Browser checks cover 860, 1024, 1180 and 1600 px widths, all dialogs and a 16-character player name. The screenshot at the top shows this version. Not tested: the frameless window on Windows (dragging, edge resizing and snap behaviour need a check on the Windows PC).


## Windows package: 2026-11-10

`tools/package-launcher-windows.ps1` builds release binaries and writes a portable package to `.local/launcher-windows/`:

- `MakoClient-<version>-windows-x64/` and `MakoClient-<version>-windows-x64.zip` with `mako-launcher.exe`, `mako-client.exe`, `WebView2Loader.dll` (GNU builds only) and `THIRD_PARTY_NOTICES.md`.
- With `-Installer`, also `MakoClient-<version>-windows-x64-setup.exe`: a per-user NSIS installer from `cargo tauri build` (needs `cargo install tauri-cli --version ^2 --locked`). The script passes a config override that enables the bundle and installs `mako-client.exe` as a resource beside the launcher. The Tauri CLI downloads NSIS on first use and rewrites the launcher `Cargo.toml` during the build; the script restores the file afterwards.

Installer behaviour (settings in `crates/mako-launcher/tauri.conf.json`):

- Installs per user into `%LOCALAPPDATA%\Mako Launcher` without administrator rights.
- Creates the "Mako Launcher" Start Menu shortcut and, on the finish page or in silent mode, the desktop shortcut.
- The launcher exe, the shortcuts, the installer, the uninstaller and the Apps list entry use the Mako icon. Publisher "Mako Client".
- The launcher exe carries version info: product and description "Mako Launcher", company "Mako Client", file and product version from `tauri.conf.json`, copyright.
- The uninstaller removes the program files, both shortcuts, the Apps list entry and the remembered install folder (`windows/installer-hooks.nsh`). Player settings (`%APPDATA%\eu.makomc.launcher`) and logs and WebView data (`%LOCALAPPDATA%\eu.makomc.launcher`) stay unless the player ticks "Delete the application data".
- Silent install: `MakoClient-<version>-windows-x64-setup.exe /S /D=<folder>`. Silent uninstall: `"<folder>\uninstall.exe" /S`.
- On ARM64 the same scripts name the files `MakoClient-<version>-windows-arm64` and `MakoClient-<version>-linux-aarch64`, and the update manifest uses `windows-aarch64` / `linux-aarch64`.

Notes:

- Works with the MSVC or GNU toolchain, also from a checkout path that contains a space. GNU `windres` passes include folders to its preprocessor without quotes, so the launcher build script reruns itself with `OUT_DIR` relative to the crate and maps the printed paths back. This needs a target folder whose path relative to the crate has no spaces, which holds for the default `target/`.
- The script fails if a binary imports a DLL that is neither in Windows nor in the package. GNU release builds only need `WebView2Loader.dll` beyond system DLLs; the UCRT is part of Windows 10 and 11.
- The launcher is a GUI-subsystem program in release builds. It starts the console-subsystem game with `CREATE_NO_WINDOW`, so no console window appears; game output goes to `%LOCALAPPDATA%\eu.makomc.launcher\logs\client.log`.
- WebView2 is part of Windows 11. The installer bootstraps it on systems without it; the portable zip does not.

Validation on Windows 11 with the GNU toolchain: the portable zip, extracted to a fresh folder, opens the launcher window with the full UI. Launch starts `mako-client.exe` from the same folder with no console window, the game window renders, and Stop ends it. The silent NSIS install (`/S /D=<dir>`) installs both binaries side by side; the installed launcher starts and stops the game, and the uninstaller removes them.

## Windows app on `main`: 2026-11-10

PR #1 is merged into `main`. The zip and the installer were rebuilt from a checkout path with a space and the default `target/` folder. Workspace formatting, Clippy and 253 tests pass there (two intentional skips).

Installer check (silent install to a scratch folder, Windows 11, GNU toolchain): Start Menu and desktop shortcuts named "Mako Client" point to the installed launcher. The Apps entry shows publisher "Mako Client", version 0.1.0 and the Mako icon. The launcher exe is a Windows GUI program with the version info above; the launcher, setup, uninstaller and shortcut icons are the Mako icon. The installed launcher opened its "Mako Client" window. Launch started `mako-client.exe` from the install folder as its child, the game window rendered, no console window appeared, and Stop ended the game. The silent uninstall removed the install folder, both shortcuts, the Apps entry and the registry key with the install folder.

## Updates: 2026-11-10

The launcher and the game client update together. `mako-client` ships inside the same bundle as the launcher (as a resource beside it in the NSIS install, inside the AppImage on Linux), so one signed update replaces both.

### How it works

- Official Tauri updater plugin (`tauri-plugin-updater`). Updates are minisign (Ed25519) signed, fetched over HTTPS and rejected without a valid signature. The signature also records the version it was made for (`requireSignedVersion`), and an update that is not newer than the running version is ignored, so a forged `latest.json` cannot force a downgrade.
- Build-time settings, read with `option_env!`: `MAKO_UPDATE_ENDPOINT` (https URL of `latest.json`, with `?target={{target}}&arch={{arch}}&current_version={{current_version}}`) and `MAKO_UPDATE_PUBKEY` (the public key text). If either is missing or invalid, or the endpoint is plain `http`, the updater is off and the UI shows nothing about updates. No real endpoint or key is in the repo.
- The request is made in Rust. It carries only the target, architecture and current version in the URL; no player name, UUID, machine id or other identifier. The webview CSP is unchanged, and the webview gets only our two commands `check_for_updates` and `install_update`, not the plugin's permissions.
- A check runs when the launcher starts and every 6 hours while it is open with Automatic updates enabled. This setting defaults to on and saves as soon as it changes. Settings also has a Check for updates button.
- Self-update works only for the Windows per-user NSIS install and the Linux AppImage (signed Linux builds since 2026-12-02, see "Linux self-update") (detected from the bundle type the Tauri bundler stamps into the binary, plus `$APPIMAGE` on Linux). In the Windows portable zip and the dev install (`tools/install-launcher.py`) the launcher only shows "Version X is available" and never replaces files.
- A status beside Check for updates shows checks, download percentage, verification, installation and errors. With Automatic updates off, Restart to update takes the same slot when ready. A brief notice on other pages announces an impending restart or installation without moving the layout. Rust guards installation while the game is starting or running.
- **Update status pill (2026-12-03).** The footer, next to the version, has a pill that shows the update state on every page. Rust emits an `update-status` event (the same state `get_state` sends) whenever the phase changes, and for downloads whenever the percent changes, so the percent is the real downloaded/total of the updater and the delta download. The webview needs `core:event:allow-listen` for this. A check runs on every start, even with Automatic updates off; with it off the check only reports "Update X available" and the Install button (the pill and the Check for updates path) starts the download. States: "Checking for updates…", "Up to date (version)" for 5 seconds, "Update X available" + Install, "Downloading X… 45%" with a bar, "Verifying X…", "Restarting to update to X…" (automatic) or "Update X ready" + Restart to update (manual), "Update ready after you close the game" while the game runs, "Installing X…", "Update failed" + Retry (the error is the tooltip), and "Can't check for updates" when offline (no error is shown; retried after 2 minutes only with Automatic updates on). Play keeps working during a download. The state logic is in `launcher/update-status.js` (tests in `launcher/test/update-status.test.js`). Browser preview: `?update=checking|up_to_date|available|downloading|ready|installing|failed|offline`, plus `autoupdate=off`, `portable` and `session=running`.
- TLS uses the platform stack (`native-tls`: Schannel on Windows, the system OpenSSL on Linux). The plugin's rustls option pulls `webpki-root-certs` (CDLA-Permissive-2.0), which `cargo deny` does not allow.
- Plain HTTP is allowed only for a local test build: the test passes a Tauri config override (`plugins.updater.dangerousInsecureTransportProtocol`) that is never part of a release.

### Keys (founder)

Create the real key once, on a trusted machine:

```sh
cargo tauri signer generate -w ~/mako-update.key
```

It writes the private key and `mako-update.key.pub` (the public key, safe to share). Choose a password.

- Keep the private key file and its password in a password manager (offline copy as well). Never put them in the repo, on a server, in a chat or in unprotected CI.
- If the private key is lost or leaked, no update can be signed any more (or a leaked key can sign fake updates). Players must then download and reinstall by hand, with a new public key built in. Keep a backup.
- The public key text goes into `MAKO_UPDATE_PUBKEY` when building a release. It is compiled into the launcher.

### Releasing

Set the environment, then run the script for each platform (they may run on different machines; each adds its entries to the same `latest.json` if you copy the release folder over, or merge by hand):

```sh
export MAKO_UPDATE_ENDPOINT='https://<update host>/latest.json?target={{target}}&arch={{arch}}&current_version={{current_version}}'
export MAKO_UPDATE_PUBKEY='<contents of mako-update.key.pub>'
export TAURI_SIGNING_PRIVATE_KEY=~/mako-update.key        # key text or file path
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD='...'           # read from the password manager, not typed into history
tools/package-launcher-linux.sh                            # Linux AppImage
```

On Windows (PowerShell, same variables as `$env:`): `tools/package-launcher-windows.ps1 -Release` (the Tauri launcher; since 0.2.0 releases come from [`package-launcher-slint.py`](#slint-launcher-packaging-2026-12-14)). Raise `version` in `crates/mako-launcher/tauri.conf.json` first.

The scripts write `.local/release/<version>/` with the installer or AppImage (the same file is the update payload) and its `.sig`, SHA-256 sums and `latest.json` (via `tools/release-manifest.py`), and print the upload list. They never print, log or write the key or password. Upload by hand: the artifacts to `<base>/<version>/`, then `latest.json` to the endpoint path last. Artifact URLs in `latest.json` are `<base>/<version>/<file>`, where `<base>` is the endpoint without its file name and query.

### Rollback

Publish the last good build again under a new, higher version number (for example 0.3.1 is bad: rebuild 0.3.0's source as 0.3.2, sign and upload it). Players on 0.3.1 then update to 0.3.2. Downgrades to a lower number are refused on purpose, so never re-upload an old version number. To stop a bad rollout quickly, set `latest.json` back to the previous good entry before it spreads.

### Tested

- Unit tests (`cargo test -p mako-launcher`): updater off without endpoint or key, https required unless the test override is on, only NSIS/AppImage installs self-update, the 6-hour schedule, the state sent to the UI, install refused while the game runs, the preference default and persistence (including old files without the field).
- `python tools/test-launcher-updates.py` (Linux): generates two throwaway key pairs in a temp folder, builds AppImage A (0.1.0) and B (0.1.1) with `tools/package-launcher-linux.sh` and a local `http://127.0.0.1` endpoint (test-only config override), and runs A from an AppImage file. Results: a manifest offering a lower version is ignored (nothing downloaded); a manifest announcing 9.9.9 for a build signed as 0.1.1 is rejected; a signature from another key is rejected; a tampered payload is rejected. After each rejection A still runs and the AppImage file is byte-identical. The valid update is downloaded and verified without touching the installed file; "Restart to update" replaces the AppImage with B byte for byte and B starts and contacts the server as 0.1.1. Manifest requests contain only `target`, `arch`, `current_version`. The test runs inside `gamescope --backend headless` and a private D-Bus session, so keys go only to that isolated display and the single-instance check cannot hand over to a launcher you have open. The restart button is reached by keyboard (Tab x5, Enter) because WebDriver could not attach to the AppImage. Rejections are proven by the unchanged file and the server log, not by reading the UI text.
- `python tools/test-launcher.py` on Wayland and X11 passes (updates off in debug builds: the update section and pill stay hidden, `auto_update` defaults on and is saved).
- Not exercised: the "install refused while the game runs" path end to end (unit tested only), the visual look of the update row and pill with updates enabled (no screenshot taken), HTTPS (the test uses http through the override), and a failed install rolling back.
- Not tested on Windows: everything (NSIS self-update, the `-Release` script, Schannel TLS), since no Windows machine was available. The Windows path follows the plugin's documented behaviour and must be tried on the PC before the first public release. Also not tested against a real HTTPS host.

### Founder decisions needed

- Domain and hosting for update files. Suggestion: Cloudflare R2 with a custom domain (fits the free tier), for example `updates.<domain>/latest.json`.
- Create the real signing key (above) and where to store it.

## Full-bleed redesign: 2026-11-11

The founder tested the top-bar build on Windows and found the design "really bad": everything sat in boxed or pill-shaped containers, the art was a small banner, a "Client exited." strip covered it, and a maximized window kept a narrow centred column with wide empty margins. This pass changes only the look; every function stays.

- **Art.** `launcher/assets/ocean.png` is a new 3840x2160 picture of our night ocean: stars, a dithered moon, islands with moonlit edges, the moon path and a shark fin cutting through it. `tools/render-launcher-art.mjs` draws it at 480x270 and scales it up 8x into an indexed PNG (26 KB) with Node's built-in `zlib` only. The output is the same on every run; regenerate it with `node tools/render-launcher-art.mjs`.
- **Full bleed.** The art fills the whole window behind the UI. `app.js` picks the smallest whole number of device pixels per art pixel that still covers the window, so the pixels stay square and the dithering stays even at every size and scale factor (3 px at 1180x780, 4 px at 1920x1080, 6 px at 2560x1440, 8 px at 3840x2160). Soft gradients darken only the top bar, the area behind the title and the bottom dock. Servers and Settings dim the scene further.
- **No boxes.** Tabs, the player name, the window buttons and the destination picker are plain text and icons. The active tab has a glowing underline. Lists are open rows split by hairlines. Inputs are underlined fields and switches are square. "Launch" is the one solid shape: a Mako-blue block with stepped pixel corners and a darker bottom edge.
- **Game state.** The strip is gone. A quiet line under Launch shows the state with a small coloured square and the same actions: "Game closed · Client log", "Game running · Stop · Client log", "Game exited with code 1 · Client log", "Game executable not found".
- **Space.** Sizes follow the window through `clamp()`; there is no fixed column. Play puts the version, Launch and the destination at the top left, the saved servers and "What's new" in a dock at the bottom, and keeps the moon and its reflection free on the right.
- **Dialogs** have no card: the content sits on a dark, blurred backdrop with underlined fields and text actions. The server dialog focuses its name field.
- The top bar keeps its order (brand, three tabs, update notice, player name, window buttons), so the update test still reaches "Restart to update" with five Tab presses. A future "Sign in with Microsoft" control goes between the update notice and the player name.
- The screenshot at the top of this page shows this version at the default 1180x780.

Validation:

- Real launcher, release build with the GNU toolchain on Windows 11: renders at 1180x780, at 1730x687 and maximized at 2560x1392. Minimize, maximize, restore and close work (clicks posted to the webview, window state read back).
- Browser preview with a stand-in for the Tauri commands: screenshots at 860x640, 1180x780, 1746x696, 1920x1032, 2000x1125, 2560x1392 and 3840x2160; the running, closed, exit-code, missing-executable and warning states, a toast, the update states in the top bar and in Settings, and all four dialogs. Add, edit and remove a server (a name with HTML renders as text), save settings and reject an invalid name, launch and stop, client log, changelog and the keyboard order all work. No horizontal scroll, no console errors, no external requests. The plain preview (`node tools/serve.mjs launcher 4322`) still shows "Browser preview".
- Not run here: `tools/test-launcher.py` and `tools/test-launcher-updates.py` (Linux only); the selectors they use are unchanged. Not checked: dragging the window by hand, and the look in WebKitGTK on Linux.

## Channels, automatic install and hosting: 2026-11-11

- **Channels.** Settings has "Update channel": Stable or Experimental (saved as `update_channel`, default Stable). `MAKO_UPDATE_ENDPOINT` may contain `{channel}`; the launcher fills in `stable` or `experimental`. Experimental asks its own manifest first and falls back to the stable manifest when the experimental one is missing (the updater moves on after a non-success status). `tools/publish-updates.ps1 -Channel stable` also writes the stable manifest to the experimental channel when the live experimental version is missing or older, so Experimental is never behind Stable. Saving a channel change clears the old update state immediately and makes Check for Updates available for the new channel. The old check is fenced: its state is marked superseded, so it can no longer change the phase, stage a download or report a failure, and it stops before the delta or full download if it has not started it yet. A delta download it is already running finishes into its own staging folder and cannot touch the active stage or the rollback files. The scheduler checks the new channel on its next cycle if automatic updates are enabled. A lower version on the other channel is never installed (no downgrades).
- **Automatic install.** The launcher waits for the webview to show the restart notice and for the game to close. It then waits four seconds before preparing the installer. An open dialog, a sign-in and a Discord link that waits in the browser hold it back, because the restart would lose them. Windows uses the NSIS progress window during the handoff. A local version marker lets the reopened launcher confirm the update after it starts the expected version. Failed checks retry after two minutes. A version whose installation failed is not downloaded again by itself: the pill shows "Update X available" with Install. If only the delta update failed, the next check takes the whole installer. An AppImage in a folder the player cannot write to says that it cannot update itself, and nothing is downloaded.
- **Defaults for releases.** `tools/package-launcher-windows.ps1 -Release [-Channel stable|experimental]` now finds everything itself: the endpoint defaults to `https://updates.makoclient.com/{channel}/latest.json?...`, the public key to `%USERPROFILE%\.mako\mako-update.key.pub` and the private key to `%USERPROFILE%\.mako\mako-update.key`. The release goes to `.local/release/<channel>/<version>/`. The manifest is written by `tools/release-manifest.mjs` (Node), because Windows has no Python by default.
- **Key.** Created on 2026-11-11 on the founder's PC in `%USERPROFILE%\.mako\` (no password). Back it up in a password manager or on a USB stick. Losing it means players must reinstall by hand.
- **Hosting.** `tools/publish-updates.ps1 -Channel <channel> [-Version x.y.z]` deploys a Cloudflare Worker with static assets (`tools/updates-worker/wrangler.jsonc`, Worker `mako-updates`) on the custom domain `updates.makoclient.com`. A Worker custom domain creates its DNS record itself, which the wrangler login can do; a Pages custom domain needs a DNS write permission that wrangler cannot get. Deploys are full snapshots, so the script first downloads the live files of the other channel, then adds the new release under `/<channel>/<version>/` and `/<channel>/latest.json` (served with `Cache-Control: no-cache`). Files over 25 MiB are refused (the first installer is 4.6 MiB). After a `stable` deploy the script uploads the x64 installer, zip and `SHA256SUMS-windows` to the GitHub release `v<version>` (needs `gh` signed in), because CI only adds the Linux and ARM64 files; if that release does not exist yet, the script stops with an error after the deploy, so create it and run the script again. One-time setup: `npx wrangler login` (done on 2026-11-11). Live since 2026-11-11: `https://updates.makoclient.com/stable/latest.json` (0.1.0).
- **First signed build.** 0.1.0 built with `-Release`: NSIS installer 4.64 MiB plus its `.sig` and `latest.json`.

## Feather-style panels: 2026-11-11

Play keeps the ocean art (now a banner, see below). Servers and Settings now sit on a solid near-black page with flat panels: an uppercase page title, a toolbar row with chips and one Mako-blue action, server cards in a grid (icon tile, name and address, square edit and red delete buttons, a blue "Join"), and settings as a two-column grid of cards (bold label left, short muted description right, the control below: rounded toggles with On/Off, round radio buttons for the channel, filled inputs).

## Banner, larger sizes, no underlines: 2026-11-11

Founder feedback on 0.1.2: the art should sit only behind the Launch area with the rest near-black, everything was too small (tabs, servers), no "Version" label above the title, and no underlines.

- **Banner.** The ocean art covers only the top of the Play page (`--banner`: 72% of the window height, 380–1000 px) and fades into `#07090d` with a CSS mask. `app.js` fits the whole-pixel scale to the banner, not the window. Servers and Settings hide it.
- **Sizes.** Base size `clamp(16px, 0.3vw + 0.7vh + 7px, 27px)` (was 14–24 px). Taller top bar, tabs at 1.12 rem, a larger brand, profile, window buttons, Launch block, quick servers, "What's new", server cards, chips, buttons and setting labels.
- **No underlines.** Removed the active-tab line, the destination underline, the section and row separators, the underlined status actions and the underline focus style. The active tab is white with a soft glow; focus is a blue outline.
- Checked in the browser preview at 1180x780, 1746x696 and 2560x1392 on Play, Servers and Settings; no console errors.

## More art, smaller title, bigger brand: 2026-11-11

Founder feedback on 0.1.3: "make more picture arts", the version title and the tabs were too big, "Mako Client" and the logo too small, and the whole look "mid".

- **Art.** `tools/render-launcher-art.mjs` now draws five pictures in one run, all deterministic and from the same palette and pixel style: the existing ocean (unchanged, byte for byte) and three new 240x135 scenes scaled up 4x to 960x540 (a fourth, a shark breaking the water, was removed on 2026-12-02): `isle.png` (a floating island with pines, a lighthouse beam and a waterfall, 5.9 KB), `dusk.png` (a blue-hour sea with a setting sun, clouds lit from below and a small fin, 5.0 KB) and `storm.png` (lightning out of noise-generated clouds, rain and rough waves, 9.2 KB). Run `node tools/render-launcher-art.mjs [output folder]`.
- **Where the art goes.** “What’s new” is three cards with an art thumbnail, a title and one line of real changelog facts (server browser, saved servers and direct connect, automatic updates with Stable or Experimental). Every saved server gets a scene tile on Play and on its Servers card, one scene per server in turn. The empty server list shows the storm, and the changelog opens with the shark. Servers and Settings get a header strip cut from the ocean.
- **Crisp pixels everywhere.** `app.js` `fitArt()` (driven by a `ResizeObserver`) gives each picture the smallest whole number of device pixels per art pixel that covers its box (at least one CSS pixel per 16 px of base size) and frames it on the art-pixel focus point in `data-focus`. Background images only, set through CSSOM, so the content security policy is unchanged.
- **Sizes.** Title “Minecraft 1.8.9” about 70% of before (`clamp(1.8rem, 1.6vw + 1.95vh, 4.5rem)`); tabs at body size (1 rem); shark mark 3 rem; “MAKO CLIENT” 1.3 rem with “CLIENT” in light Mako blue. Launch, destination, status, section labels, links and quick-server rows were scaled to match.
- **Cards.** Dark surfaces with a faint edge and 10 px corners for quick servers and news cards. No pills, no underlines, no boxed tabs; focus is still the blue outline.
- Element IDs and classes used by the native tests are unchanged (`.quick-server .quick-join`, `#whats-new`, `#build-dialog`, …), and the top bar order is unchanged, so the update button is still the 5th Tab stop. The changelog title and the “What’s new” version now follow the running launcher version.

Validation: browser preview served from the worktree, rendered in headless Chrome at 1180x780, 1746x696, 2560x1392, 860x640 and 1180x780 at 125% scale: Play, Servers (with one, three and no servers), Settings, the changelog and the server dialog. Add, edit (a name with HTML renders as text), remove, settings save, quick-server rows and no horizontal scroll checked by script; no console errors and no external requests. `cargo fmt --all --check`, `cargo clippy -p mako-launcher --all-targets -- -D warnings` and `cargo test -p mako-launcher` pass. Not run here: the native `tools/test-launcher.py` and `tools/test-launcher-updates.py` (Linux only), and the real Windows window (drag, minimize, maximize, close code is unchanged).

## Versions and mods, no servers: 2026-11-12

The founder: the launcher must be ready for switching game versions and for mods, and the saved servers and the launch destination were useless (the game has its own server browser).

- **Removed.** The Servers tab and page, the server dialogs, the quick "Servers" rows on Play and the Destination picker, with their CSS and the launcher-side server and destination code (`Server`, `Target`, `--connect`). Launch always opens the game main menu. Old `preferences.json` files that still contain `servers` load without a warning; the field is ignored and dropped on the next save (unit test `old_files_with_servers_still_load`).
- **Versions.** `crates/mako-launcher/src/versions.rs` holds the `GameVersion` list: id, display name, protocol and an available flag. Now: Minecraft 1.8.9 (protocol 47, available) and Minecraft 1.21.11 (protocol 774, not available). Play shows a "Version" picker next to Launch; versions that are not available stay in the list, disabled, as "Minecraft 1.21.11 · Coming soon". The title follows the chosen version. The choice is saved as `game_version` (default `1.8.9`) and passed to the game as `--game-version <id>`. Saving or launching with an unknown or unavailable version is refused. A file that names a version this build does not offer (for example after a downgrade) falls back to 1.8.9 on load. The current game ignores the flag; a multi-version game reads it, and a new version is one new list entry.
- **Mods.** Mods will come through peakstone.app, the founder's mod platform. The new Mods tab says "Mods are coming soon via peakstone.app" as plain text: the launcher has no opener plugin, so it does not link, and it makes no request (the CSP is unchanged). Below are category filters (All, PvP HUD, Performance, Visual), a search field and cards for the planned built-in PvP mods: keystrokes, CPS, FPS, armor status, potion status, coordinates and toggle sprint, each marked "Coming soon". Filters, search, the settings buttons and the switches are disabled. The cards and categories come from `crates/mako-launcher/src/mods.rs`: a `Mod` has id, name, description, category (`pvp_hud`, `performance`, `visual`), source (`builtin` or `peakstone`) and an available flag. Preferences have `enabled_mods`, a list of source plus id, empty for now; validation accepts only available mods, so nothing can be enabled yet.
- **Rules for mods.** Hard rule 5 in `CONTRIBUTING.md` applies to every mod, built in or from peakstone.app: no unfair advantage (no reach, aim assist, autoclicker, X-ray, ESP or anything a server would call cheating), and every mod can be turned off by servers through the server API. The Mods page says this too.
- **Kept.** The ocean banner, "What's new" cards (the "Saved servers" card now says it is the game's list), Settings, the update notice and "Restart to update", window controls, keyboard focus and the CSP. The top bar order is brand, Play, Mods, Settings, update notice, so "Restart to update" is still the 5th Tab stop for `tools/test-launcher-updates.py`. The "Sign in with Microsoft" area at the top right is untouched.
- **Native test.** `tools/test-launcher.py` no longer uses `.quick-server` or a fixture server. It starts from an old preferences file with servers, checks the tabs, the version picker and the Mods page, rejects invalid names, versions and mods over IPC, launches through Launch, rejects a duplicate launch, opens the client log, kills the game to check the unexpected-exit state, launches and stops again, and checks persistence after a restart. The login and movement check against a protocol-47 fixture is gone, because the launcher no longer connects the game to a server.

Validation: browser preview (`node tools/serve.mjs launcher <port>`) in headless Chrome at 1180x780, 1746x696, 2560x1392 and 860x640 on Play, Mods and Settings: no horizontal scroll, no console errors, no external requests; 7 mod cards with all controls disabled; the 1.21.11 option disabled. The screenshot at the top of this page shows Play at 1180x780.
## Microsoft sign-in and the owner gate: 2026-11-12

### What the player sees

- **Sign in with Microsoft** opens the default browser and returns to the launcher through an OAuth authorization-code callback with PKCE. The launcher listens on IPv4 loopback and validates the random state before exchanging the code. The browser tab then shows a Mako page ("You are signed in", no scripts, styles inline only) that moves on to makoclient.com after 4 seconds, and the launcher window comes to the front (unminimized and focused; on Wayland GNOME may show a "ready" notice instead). A declined or failed sign-in shows "Sign-in did not finish" and stays. Adding an account from the game does not raise the launcher. **Via link** opens the device sign-in page and shows a code for manual entry. Cancel stops either attempt.
- Signed in: the player name becomes the Minecraft name, with the skin head (face plus hat layer, made in Rust as an 8×8 PNG `data:` URL), and **Sign out**.
- On start the launcher shows the saved account at once: the name and the UUID come from the account list (`accounts.json`, no token), the head from the skin cache, and Play is enabled. The refresh from the refresh token runs in the background (`Accounts::restore`). Pressing Play before it ends waits for it: one check at a time, so Play and the refresh never use the same refresh token twice, and when the refresh succeeds Play goes on with that session. If it fails, the page falls back to the usual error and sign-in button (the same text as before). The account list file keeps the hash of the skin texture (`skin`, hex only, checked on load) next to the name so the head can be found in the cache. Nothing else changed in where tokens live: the refresh token stays in the system keychain, the access token in memory only. A saved sign-in from before the account list existed has no name yet, so it still shows "Signing in…" until the refresh ends.
- Clear messages: no Xbox profile, Xbox not in the region, adult verification, child account outside a family, Xbox ban, Xbox privacy blocks online play, no Minecraft licence, no Minecraft profile yet, **"Mojang refused Minecraft sign-in for this app. Update the launcher and try again."** (HTTP 403 on `login_with_xbox`; the app is approved, so this means a wrong client ID or revoked access), too many attempts, offline, sign-in expired.

### Owner gate

- Launch checks with the Minecraft services unless the account was checked in the last 15 minutes: if the Minecraft token has less than an hour left, the whole chain is refreshed from the refresh token; otherwise entitlements and profile are checked again. Signing in, restoring a saved sign-in and the whole-chain refresh count as a check, and so does the check the launcher makes in the background when its window gets focus and the last check is more than 3 minutes old (so Play does not wait for the network after the launcher has been open for a while). One check at a time: Play waits for a check that is already running. The background check never marks the account as failed; if it fails, Play repeats it and reports the error. Only an account that owns Java Edition (`game_minecraft` or `product_minecraft`) and has a profile can start the game. This applies to the main menu, the demo, offline-mode and online-mode servers.
- No network means no start. There is no offline fallback.
- A build without a valid client ID cannot start the game: "This build of the launcher has no Microsoft sign-in, so it cannot start the game."
- The release game (`mako-client` built without `debug_assertions` and without the `dev` feature) refuses to start without `--session-from-stdin`. Debug builds of the game still start without it, so `cargo run -p mako-client` for headless bots, difftests and the local test servers keeps working. The benchmark and Tracy builds use `--features dev`.

### Client ID

- Built in: `da60a994-91b6-429f-b875-ae0dbd7a5baa` (Azure app "Mako", personal Microsoft accounts only, public client flows on, no secret). Client IDs are public.
- The browser flow requires `http://localhost` under **Mobile and desktop applications** in the Azure app registration. Confirm it with a real account in Dev before publishing an official build. Dev stores Microsoft refresh tokens under `eu.makomc.launcher.dev`, separate from the official launcher.
- Build time: `MAKO_MSA_CLIENT_ID` replaces it; set to an empty value to build without sign-in.
- Run time: the environment variable `MAKO_MSA_CLIENT_ID` overrides the built-in value (empty or unset = built-in value).

### Dev build

For testing without sign-in (offline play). Cargo feature `dev` on `mako-launcher` and `mako-client`; normal and release builds do not have it, so the gate always applies there.

- Starts the game without sign-in, with the offline player name, like before.
- The Play page has a **Singleplayer** button next to Launch (see "Singleplayer in normal builds" below). It starts the client with `--singleplayer`. The client builds an in-memory Rust overworld. There is no Java runtime and no official server jar. The in-game Singleplayer button opens the same world.
- Shows a **DEV** mark in the top bar. Sign-in still works there.
- Updater off.
- Own product name **Mako Launcher Dev** and identifier `eu.makomc.launcher.dev`: its own install folder, Start Menu entry, data folder, settings and single-instance lock, so it installs next to the normal app.
- Windows installer: `tools\package-launcher-windows.ps1 -Dev -Installer` writes `.local\launcher-windows\MakoClient-Dev-<version>-windows-x64-setup.exe` (and the portable `MakoClient-Dev-<version>-windows-x64.zip`). `-Dev` refuses `-Release`, and `tools\publish-updates.ps1` refuses any release folder that contains a Dev file.
- Linux install: `python tools/install-launcher.py --dev` installs it as **Mako Launcher Dev** in `~/.local/lib/mako-client-dev` with its own menu entry, next to the normal app. Add `--release` for optimized binaries.
- Local runs: `cargo run -p mako-launcher --features dev`. `python tools/test-launcher.py` needs a Dev launcher (`cargo build -p mako-client -p mako-launcher --features mako-launcher/dev`) because it plays offline against its fixture.
- Slint launcher Dev build: cargo feature `dev` on `mako-launcher-slint` (it turns on `mako-launcher-core/dev`). `python tools/package-launcher-slint.py windows|linux --dev` builds it with `mako-client/dev` and writes `MakoClient-Dev-<version>-windows-<arch>-setup.exe` and `.zip`, or `MakoClient-Dev-<version>-linux-<arch>.AppImage`; `--dev` refuses `--release`. Own product name **Mako Launcher Dev**, identifier `eu.makomc.launcher.dev` (own config, data and cache folders), single-instance name and install folder; its installer never touches, migrates or stops the normal app. The GitHub workflow **Dev build (Slint)** (`.github/workflows/dev-build-slint.yml`, manual, unsigned) uploads the files as workflow artifacts.

### Tested (mock servers only, no real Microsoft calls)

- `mako-protocol`: server hash with the public examples (`Notch`, `jeb_`, `simon`), CFB8 against the NIST SP 800-38A vector and across split reads and writes, RSA with a generated 1024-bit key, malformed and oversized Encryption Requests, a full encrypted online login against a fake server, a failed session join, a bad key and a repeated request.
- `mako-auth`: device code (pending, slow down, declined, expired, cancelled, broken replies), refresh and `invalid_grant`, Xbox and XSTS bodies, every XErr code, `login_with_xbox` 403 and 429, no licence, no profile, invalid profiles, skin URL checks, session join and its errors, the stdin handoff (round trip, size limit, invalid input), offline.
- `mako-launcher`: client ID default and overrides, the keychain splitting with the 2560-byte limit, sign-in → only the refresh token stored under the profile UUID → session for launch, restore on start, add, switch and remove accounts, the account list file, migration of the old single token, cancel, no licence, no client ID, the Dev versus normal gate decision, the skin head, and the stdin handoff to a real child process with the token absent from the arguments, keychain item names per account and removal of one account's pieces only (fake keychain), the account channel with a fake provider and with a real child process (account list, switch, unknown account, broken lines, no token in the log).
- `mako-client`: the launcher link request/reply flow over pipes (list, switch, stale replies, failure, closed launcher) under a strict logger that fails on any token-shaped line.
- Not tested yet: the real Windows Credential Manager and Secret Service, the UI in the native window. A real Microsoft account and real online-mode servers were checked on 2026-11-23 (see below).

### Real-account checks

Mojang approved our Azure app (confirmed by the founder on 2026-11-18), so these can run now:

1. Sign in with a personal Microsoft account that owns Java Edition: code, browser confirmation, name and head appear.
2. Restart the launcher: the sign-in comes back without a code (keychain).
3. Launch: the game starts with the Minecraft name.
4. Join an online-mode 1.8.9 server (for example a vanilla server with `online-mode=true`): the login passes, the server shows the right UUID and skin.
5. Sign out, then Launch: the launcher refuses.
6. An account without Java Edition: "does not own Minecraft: Java Edition".

Result 2026-11-23 (founder, Windows, Stable build): steps 1, 3 and 4 pass. Sign-in with a real account works, the game starts with the Minecraft name, and online-mode joins work, including Hypixel. Steps 2, 5 and 6 are not recorded yet.

## Launcher polish: 2026-11-12

The founder's feedback on the 0.1.6 launcher: a plain "Sign in with Microsoft" link, an editable player name although the name comes from the account, a "mid" version picker, a green status dot and "·" separators that looked "AI-made", an odd green "Running" state and a launch area that sat too low.

- **Sign in with Microsoft.** A button that follows Microsoft's sign-in branding: the four-square Microsoft logo (inline SVG: `#f25022`, `#7fba00`, `#00a4ef`, `#ffb900`) before the text "Sign in with Microsoft", on the dark-theme fill `#2f2f2f` with white Segoe UI semibold text (Poppins where Segoe UI is missing). While a sign-in starts, or an old saved sign-in with no name yet is checked, it says "Signing in…"; a saved account shows its name at once. The device code line and "Cancel" are unchanged.
- **Account in the top bar.** Signed in: the skin head (face plus hat layer, 8x8, scaled up pixelated, 1.75 rem) and the Minecraft name with a small caret. It opens a menu with "Sign out". Without a skin, a neutral dark square stands in for the head. Signed out: only the sign-in button. Normal builds no longer show the editable "MakoDev" name or the "Player name" setting card. Dev builds (no sign-in needed) keep both.
- **Skin cache.** The launcher fetches the active skin only from `https://textures.minecraft.net/texture/<hash>` (the hash is checked; other hosts are refused) and caches the PNG in the app cache directory as `skins/<hash>.png` (at most 256 KB). The texture hash names the content, so a cached file never goes stale, and a signed-in start shows the head without a download. Only the head `data:` URL goes to the web view, never a token. Unit test: `skins_are_cached_by_texture_hash_and_reused_without_a_download`.
- **Version picker.** A button next to Launch, the same height, with a cube icon, a small "Version" label and the chosen version. It opens a list: "Minecraft 1.8.9" with "PvP" under it and a check mark, and "Minecraft 1.21.11" with "Latest release", dimmed and marked "Coming soon". `GameVersion` has a new `summary` field for that line. Keyboard: Arrow Down or Up opens the list; arrows, Home and End move; Enter or Space picks; Escape closes and returns focus to the button; Tab closes. A click outside closes it. The list opens upward when there is no room below. The account menu uses the same code.
- **Game state.** The status dot and the "·" separators are gone. While the game runs, Launch becomes a calm dark "Running" block with a thin light edge (no green, no glow). The line under it holds two small text buttons with icons: "Stop game" and "Client log". In the Slint launcher "Stop game" asks the game to quit, so that it saves the world like a click on its X does (SIGTERM on Linux and macOS, `WM_CLOSE` to its window on Windows), and ends it by force after 10 seconds; the Tauri launcher ends it at once. After an exit the line shows the state ("Game closed", or "Game exited with code 1" in soft red) and "Client log".
- **Layout.** The banner is a grid: the title and launch row sit at about two thirds of the banner height instead of at its bottom edge, so the launch area is higher. The banner still fills the free height, so the page stays stable when maximized.
- **Browser preview.** `node tools/serve.mjs launcher <port>` has stand-in states in the query string: `?account=signed-in` (a stand-in name and an original 8x8 head drawn in code), `?account=waiting`, `?account=failed` (the sign-in error a failed background refresh leaves), `?session=running`, `?session=failed`, `?session=crashed` (with `&sharing` for the sent text) and `?dev`. Launch and "Stop game" switch the stand-in state.
- **Native test.** `tools/test-launcher.py` reads the version picker from `#game-version[data-value]` and `#version-list [aria-disabled]`, and waits for `#launch-status[data-tone=error]` instead of the removed status dot.

Validation: browser preview in headless Chrome at 1180x780, 1920x1040 and 2560x1392 (signed out, signed in, waiting with Dev, running, failed): no horizontal scroll and no console errors. The keyboard path through the version list was checked in a browser. `cargo test -p mako-launcher -p mako-auth` and `cargo clippy -p mako-launcher -p mako-auth --all-targets -- -D warnings` pass. The native `tools/test-launcher.py` run was not repeated. The screenshot at the top of this page shows Play signed in at 1180x780.

## Account panel: 2026-11-12

The account control moved into a panel. The top bar shows one button: the skin head and Minecraft name when signed in, or a blank head and "Sign in" when not (Dev builds without sign-in show the player name and open Settings). The button opens the Account panel, a small dialog: signed in, it lists the account with its head and "Sign out"; signed out, it shows "Sign in with Microsoft" with the Microsoft logo and "Use a code instead" (device code). While a device code is pending, the code and "Cancel" appear in the panel. Several accounts are described in the section below.

The "What's new" cards on Play became a short strip: "Server browser and saved servers" and a Peakstone entry that opens the Mods page.

## Centred launch and lifecycle: 2026-11-14

- **Top bar.** A three-column grid (`1fr auto 1fr`) keeps Play, Mods and Settings in the exact middle whatever the account name is. The tabs sit in a pill with a blue active state. On the right: a `DEV` badge in Dev builds or `BETA` in 0.x and pre-release builds, the account pill and the window controls. Signed out, the pill shows a pixel silhouette and "Sign in" and opens the sign-in panel. Signed in, it shows the skin head and name and opens a menu with "Use another account" and "Sign out". The window controls are 46x32 px at the top-right edge; Close turns red on hover.
- **Hero.** The art stays unobstructed; a soft radial shade sits only behind the centre. One 268 px split button in the middle: "Launch Mako" (`#1688ff`, hover `#2594ff`) on top and the version bar ("Minecraft 1.8.9" with a cube and a caret) under it. The version bar is the only place on Play that shows the version; its list names 1.8.9 "Legacy PvP" and 1.21.11 "Modern SMP" (still "Coming soon", because the backend cannot launch it). Launch while signed out opens the sign-in panel and launches once the sign-in succeeds; Dev builds still launch offline. The label reads "Launching..." and "Running".
- **Hero corners.** Bottom right: "Client Log" (the log dialog reloads every second while open and follows the end) and "Game Settings" (opens the Settings page; earlier called Instance Settings; there are no JVM or memory settings because the client is native). Bottom left: "Running • 1.8.9" with a stop button, only while the game runs. Exit errors show in the notice line above the page.
- **What's new.** The version number left the heading. Two identical cards with an arrow and a blue edge on hover: "Server browser and saved servers" opens a short Servers page (the browser lives in the game's Multiplayer screen), "Peakstone Mods" opens Mods. "Changelog" opens the changelog dialog.
- **Window lifecycle.** After a successful launch, `process::close_until_exit` closes the main window and polls the child every 500 ms; when it exits (any exit code) the window is built again from the config, shown and focused. Starting the launcher again while the game runs also opens it. Since 2026-12-02 the window is closed, not hidden, so its web view does not hold RAM for the whole game: the founder's launcher used about 136 MB (PSS: 37 MB launcher, 91 MB WebKit web process, 8 MB network process), and only the launcher process and WebKit's network process stay while the game runs. On Linux the web process is ended explicitly first (`webkit_web_view_terminate_web_process`), because WebKitGTK kept it after the window closed and started a second one on reopening (measured under Xvfb with a fake client). The app stays alive with no window while the game runs (`RunEvent::ExitRequested` is refused then), because the game's account requests go to the launcher. The page reloads when the window opens again and takes its state (exit code, crash) from the Rust side. With "Launcher while playing: keep open" the window stays. When the player closes it during play, the Slint launcher waits for the game too: it ends when the game ends well and shows its window again when the game crashed. Not measured yet: WebView2 on Windows. The minimum window size is 1024x640.

Validation: headless Edge screenshots of the browser preview at 1024x640 and 1920x1080 (signed out, signed in, running, Dev). `tools/test-launcher.py` was updated for the new exit notice but not run.

## Several accounts and a plain top bar

- The top bar has no pills: the tabs, the Dev badge and the account control are plain text on the background; hover only changes the text colour.
- Signed out, the account control shows "Sign in" (no Microsoft logo in the top bar since 2026-11-29; the Sign in with Microsoft button in the panel keeps it). Signed in, it shows the player's own head (cut from their skin, fetched at runtime and cached by texture hash) and the name; without a skin it shows only the name.
- With at least one account the control opens a menu: every account (click to make it active, the cross removes it) and "Add account". Adding opens the usual sign-in panel; cancelling it returns to the active account, and so does a sign-in that fails, with the reason as a notice.
- Each account has its own keychain item keyed by the Minecraft profile UUID. If the Windows Credential Manager is full, the item is an encrypted file in `sign-in` instead (see `05-security.md`). `accounts.json` next to `preferences.json` keeps only UUID, name and the active account. Launch uses the active account. Up to 8 accounts. The old single stored token is migrated on the next start, so an existing sign-in stays.

## In-game account switcher

- The launcher sets `MAKO_ACCOUNT_LINK` for signed-in launches. When the client signals support on stdout, the launcher keeps stdin open after the first session line. Older builds receive EOF after a two-second startup timeout. The account channel then uses one JSON line per message (`Request::Accounts`, `Switch`, `AddAccount`, `AddStatus`, `CancelAdd` and `RemoveAccount`; `Reply::Accounts`, `Session`, `Adding` and `Failed` in `mako_auth::channel`). The launcher side is `crates/mako-launcher/src/link.rs`, the client side `crates/mako-client/src/launcher_link.rs`.
- Title screen and pause menu: a profile pill (skin head, name, chevron) in the top right corner opens a list of the launcher's accounts. Picking one asks the launcher for a session: it makes that account active (as in the launcher menu), refreshes it from its keychain item, checks the beta gate and sends a fresh session. The client then uses the new name, UUID and token, reloads that account's mod settings and restarts cosmetics sync. Failures are shown under the list.
- Pause menu: the pill opens a confirmation, "This disconnects you from the server." (in singleplayer: "This saves the world and leaves it."). "Disconnect and switch" leaves the game and opens the account list on the title screen; "Cancel" or Escape returns to the pause menu.
- The account list also adds and removes accounts. Each row shows the account's head (read from the public Mojang profile, no token) and name; a small cross on the right asks "Remove account <name>?" and then tells the launcher to delete the account and its keychain item. The account being played has no usable cross. "Add account" asks the launcher to start Microsoft sign-in in the browser (the launcher owns sign-in and the keychain, the client never sees a Microsoft, Xbox or Minecraft token). While it waits, the client asks `AddStatus` every 700 ms and shows "Finish sign-in in your browser...". "Use a code instead" restarts it as a device-code sign-in and shows the code and page; "Cancel" stops it. When the launcher reports the account the list refreshes; a launcher error is shown under the list. The pill is hidden when the client was not started by the launcher or the launcher closed the channel. Only the newest request counts; older replies are ignored.

### Singleplayer in normal builds

The **Singleplayer** button is on the Play page in every build, as a secondary button under Play (see "Singleplayer back under Play" below). It starts the client with `--singleplayer`, which opens the in-memory Rust overworld (no Java, no official server). In a normal build the button needs a signed-in Microsoft account that owns Minecraft: Java Edition, the same rule as Launch: signed out, it opens the sign-in panel and starts Singleplayer after the sign-in succeeds. The client only honours `--singleplayer` in a normal build when the launcher passed it a session on stdin. The Dev build still starts it offline.

## Animated night scene and Play button: 2026-11-15

The founder found the hero flat and the centre button plain.

- **More detail in the art.** `tools/render-launcher-art.mjs` now adds a dithered Milky Way band with extra stars, a hazy third mountain layer, a lighthouse on a rock at the left (lamp at art pixel 98,115) and a sailing boat on the horizon (x 214). The shark fin is no longer baked into `ocean.png`; the scene layer draws it.
- **Scene layer.** `launcher/scene.js` draws a transparent 480x270 canvas over the banner, on the same art-pixel grid (`app.js` sizes and moves it together with the background in `fitArt`). It animates twinkling stars, three drifting moonlit cloud streaks, a shooting star every 5–12 s, glints on the moon path, the lighthouse beam sweeping across the sea, the boat's blinking lamp and the shark fin swimming across with a wake. It draws at most 24 frames per second into one `ImageData`, stops while the Play page or the window is hidden, and shows one still frame with `prefers-reduced-motion`. The coordinates in `scene.js` must match the generator.
- **Play button.** "Launch Mako" became a 5 rem "PLAY" block with stepped pixel corners, a bevel, a slow glow and a light sweep, with the selected version under the label (`#launch-version`). Hover lifts it, press pushes it down. "Launching..." shows moving stripes; "Running" is dark. Singleplayer and the version picker sit side by side under it as smaller glass blocks with the same corners; the version list opens under the picker, right-aligned, 24 rem wide.

Validation: browser preview at 1024x640 and 1180x780 (idle, hover, version list open, launching, running; canvas content changes between frames). Native `tools/test-launcher.py --backend wayland` in a Dev build passes the Play, Mods, settings and launch steps; it then times out on the client-log screenshot while the window is hidden for the running game, which is the hide-while-running behaviour, not the new UI.

### Slower scene, the mako jump and no pills (2026-11-15)

- **Slower.** The scene draws 12 frames per second when only slow things move and 30 during a jump, splash or shooting star. Stars twinkle slowly (36 of them), clouds drift at 0.35–0.8 art pixels per second, shooting stars come every 25–60 s, the beam turns once in about 30 s and the fin swims at 2.5 art pixels per second. The PLAY glow pulses every 7 s and the light sweep runs every 11 s.
- **The mako jump.** Once in a while (first after 40–70 s, then every 70–140 s) the fin dives and a mako shark leaps out of the water in a 2.6 s arc, then lands with a splash and foam rings; the fin continues from where it landed. Clicking the water in the banner makes it jump at once. The shark is our own pixel sprite drawn from simple shapes in `scene.js`. Reduced motion turns the jump off.
- **No pills.** "Client Log", "Game Settings" and the running status are plain text with an icon and a soft shadow; a dark fade along the banner's bottom edge keeps them readable over the water.
- **Back to the left (2026-11-15).** Testers preferred the old top-left placement, so the PLAY block, Singleplayer and the version picker sit at the top-left of the banner again (padding `clamp(1.5rem, 7vh, 4rem)` × `clamp(1.5rem, 4vw, 3.5rem)`), with the soft shade behind them. The art is framed on `240,116` and may lose up to 60 rows at the top, so the sea, the fin and the lighthouse stay visible at 1024x640.

## Play block in the bottom-left corner: 2026-11-17

- **Placement.** The Play block sits in the bottom-left corner of the banner (`place-items: end start`, padding `clamp(1.25rem, 4vh, 2.5rem)` x `clamp(1.25rem, 3vw, 2.5rem)`). The soft shade moved with it (`16% 82%`). The running status with Stop moved to the top-left corner so it does not cover the button.
- **Play button.** 3.5 rem high, 20 rem wide, the normal `--radius` corners and a flat `--accent` fill (`--accent-hover` on hover). The label "PLAY" uses the brand font (Tektur, 700, uppercase, 0.12 em tracking) like the wordmark and headings. The stepped corners, bevel, glow pulse, light sweep and the version line under the label are gone; `#launch-version` stays in the markup but is hidden, because the version picker right below shows the version.
- **Benchmark removed.** The Benchmark button and its `launch_benchmark` command are gone; the benchmark still runs with `--benchmark` from the command line.
- **Version picker.** Rounded 8 px corners, full width under the Singleplayer button, and its list opens upward, left-aligned, 20 rem wide. How versions are offered is still open.

## Singleplayer back under Play: 2026-11-18

- **Decision.** The founder kept Benchmark removed and brought Singleplayer back in the launcher. This is a follow-up to the 2026-11-17 Play block redesign.
- **Button.** A full-width secondary button between Play and the version picker. It has the same 8 px corners, glass fill and font as the version picker, and is 2.5 rem high, so it is less prominent than Play. Disabled while the game starts or runs, like Play.
- **Command.** `launch_singleplayer` starts the client with `--singleplayer`. It shares the start path with `launch_client`; the start mode is `process::Start` with `Multiplayer` and `Singleplayer` only.

Validation: launcher built and run on Windows 11 at 1180x780; browser preview at the same size. `cargo clippy -p mako-launcher --all-targets -- -D warnings` and `cargo test -p mako-launcher` (43 passed, 1 ignored) pass. Not checked: narrow windows, the starting and running button states, and WebKitGTK on Linux.

## Crash reports and usage statistics consent: 2026-11-18

The client sends nothing by itself. The launcher passes the player's choices as flags.

- `crash_reports` (default on): crash reports are sent automatically. Settings, Privacy, "Send crash reports automatically" turns them off. When off, the launcher passes `--no-crash-reports`.
- `analytics` (default unset): usage statistics and benchmark results need consent. On first start, while the preference is unset, the launcher shows a dialog "Help improve Mako" that lists what is shared (usage statistics: game version, exact OS version, graphics card, the settings that affect speed, FPS, slow frame counts, play time, random install ID; benchmark results: CPU, RAM, graphics card, resolution, benchmark numbers) and what never is (name, account, IP address, servers, chat). "Allow" is the highlighted button and "No thanks" sits beside it at the same size. Nothing is pre-ticked and nothing is sent before an answer. The answer is saved as `true` or `false`. Closing the dialog with Escape saves nothing, so it asks again next start.
- Settings, Privacy, "Share usage statistics and benchmark results" changes the answer later. It shows Off while unset. When on, the launcher passes `--analytics`; unset or off passes nothing. An answer is stored with `analytics_version` (current 2). A "yes" from an older version counts as not given: nothing is passed and the dialog asks again once, with the new text; a "no" stays.
- With `--analytics`, the client sends each finished benchmark result to `api.makoclient.com` by itself (no second question per run). Without it, nothing is sent. Dev and debug builds never send.
- Old preference files without these fields load as unset and crash reports on.
- Settings, Privacy, "Send nothing" (2026-12-01): one button that turns off crash reports, the daily player count and usage statistics together, in a single save. When all three are off it reads "Reports off" and is disabled ("All off" until 2026-12-31, which sounded as if nothing at all was sent). Update checks, the beta access check, cosmetics and Mako Coins are not telemetry and are not affected; the list behind "See everything we send" names them.

## Crash dialog: 2026-11-18

- When the game ends, the launcher looks in the client's `crash-reports` folder (`MAKO_CONFIG_DIR`, `%APPDATA%\mako-client`, `~/.config/mako-client`) for a `crash-*.txt` file written since the start. Session state then carries `crash` (the file name).
- The launcher shows the dialog "The game crashed" once per report. "Open report" opens the file in the default app (`open_crash_report`). "Copy report" copies the text, read up to 256 KB (`read_crash_report`).
- The dialog says whether the report is sent. It is sent only when "Send crash reports automatically" is on and the build is not Dev. The launcher has no upload code: the client puts the error text and backtrace into its telemetry outbox and sends it on the next start (see `docs/05-security.md`).
- Tested: a Dev client crashed on purpose on Windows wrote a report with no tokens. Not tested: the dialog in the native launcher window on Windows and in WebKitGTK on Linux.

## Servers and Mods pages: 2026-11-19

- **Servers.** The launcher keeps no server list: saved servers and the server browser live in the game's Multiplayer screen. The page has the ocean header strip, a Launch Mako button and three cards (server browser, direct connect, saved servers) that say where each lives.
- **Mods.** The launcher does not store mod settings (they are per player, in the game), so the page shows no switches. It has the storm header strip, a "Change these in game: Right Shift" line, category filters (All, PvP HUD, Visual, Performance, with counts) and one card per built-in mod with its category and one line of description. The list in `launcher/app.js` (`MODS`) copies `crates/mako-mods/src/catalog.rs`; update both when a mod is added. Peakstone mods are plain text "coming soon", not a link.

## Beta gate: 2026-11-19

- After sign-in the launcher logs in to our account Worker (`crates/mako-launcher/src/beta.rs`, `mako-auth/src/backend.rs`): `GET /v1/config`, then the session-server login (the launcher calls Mojang `join` itself, the Worker only learns the name and a random server id), then `GET /v1/me`. No Microsoft or Minecraft token is sent to us. Our token lives in memory only, is reused for up to 50 minutes and is never written to disk.
- `beta_gate` off (default): nothing changes. `beta_gate` on and no `beta` entitlement: Play, Singleplayer and Launch Mako are replaced by a short note and "Check again" (since 2026-11-29 the client is free, so there is no purchase or waitlist button; the gate stays off). The launcher also re-checks when the window comes back to the front. Launch is refused in the Rust code too, not only hidden.
- While the first answer is pending, Play shows "Checking beta access..." and is disabled.
- Offline: the last result per account is cached in `entitlements.json` (config folder, no tokens, at most 32 accounts). A verified player is never locked out when the backend is down. A player the launcher has never verified is locked out only if the last known gate was on.
- The Dev build ignores the gate.
- Browser preview fixtures: `?account=signed-in&beta=locked`, `beta=checking`, add `&offline` for the offline text.
- Not done yet: the launcher does not pass our token to the game.

## Release 0.1.8 and the real update test: 2026-11-19

- Release 0.1.8 was built on the Windows PC from `main` (`tools\package-launcher-windows.ps1 -Release -Channel experimental`, then `-Channel stable`) and published with `tools\publish-updates.ps1` to `https://updates.makoclient.com`. Both channels serve 0.1.8; the stable installer downloaded from the host has the same SHA-256 as the local file.
- Update tested on Windows 11 over real HTTPS: the signed 0.1.7 installer from the stable channel was installed, the channel was set to Experimental, and the launcher was started. It found 0.1.8, downloaded it, verified the signature, installed it by itself and restarted as "Mako Launcher 0.1.8". The game then started from the new install, and a singleplayer world opened.
- Finding: 0.1.7 was installed as "Mako Client" (folder `%LOCALAPPDATA%\Mako Client`), but 0.1.8 uses the product name "Mako Launcher" (commit 8d685e4e). The update therefore installs into `%LOCALAPPDATA%\Mako Launcher` and leaves the old "Mako Client" install, shortcut and Apps entry behind. Users who update from a release older than the rename keep a second, outdated copy until they remove it.
- **Old-name cleanup.** The NSIS hook `NSIS_HOOK_POSTINSTALL` in `crates/mako-launcher/windows/installer-hooks.nsh` removes a leftover per-user "Mako Client" install (releases up to 0.1.7) when the "Mako Launcher" installer runs, also during a self-update. It runs only for the product name "Mako Launcher" (not Dev builds), and only if the Apps entry `Uninstall\Mako Client` has the display name "Mako Client". It runs the old uninstaller silently, then removes remaining files, the "Mako Client" Start Menu and desktop shortcuts and the old registry keys. The old install folder is never the new one. Settings, accounts and logs stay: both names use the same identifier `eu.makomc.launcher`, so no migration is needed. `.minecraft`, worlds and the Dev app are not touched.

## Settings import commands: 2026-11-20

Backend for importing settings from other clients (#332, [plan](plans/2026-11-20-client-importer.md)). The Settings page uses them (see "Settings import UI" below). The file work runs on a blocking thread. The Mako config folder is `mako_mods::config_dir()`, the same rule as the game (`MAKO_CONFIG_DIR`, then `%APPDATA%/mako-client`, then XDG). Errors are plain strings, like the other commands.

| Command | Arguments (JS) | Returns |
| --- | --- | --- |
| `import_detect` | none | `[{source, label, profile, minecraft_version, supported}]`, `source` is `lunar`, `dawn`, `badlion`, `labymod` or `vanilla` |
| `import_preview` | `{source}` | `ImportPlan`: `{source, label, profile, minecraft_version, groups: [{group, items: [...]}], unmapped: [{item, reason: {kind, mod?}}]}` |
| `import_apply` | `{source, selectedIds}` | `{backup: Backup or null, applied: [item id]}` |
| `import_undo` | `{backupId}` | the restored `Backup` |

- `group` is `video`, `controls`, `sound`, `packs`, `servers`, `mods` or `hud`. An item is `{id, group, label, current, imported, selected, unchanged, best_effort}`. `current` is `null` when Mako has no value yet. Values are tagged by `kind`: `text {text, shown}`, `switch {on}`, `number {number}`, `choice {index, name}`, `key {codes}`, `color {rgba}`, `placement {x, y, scale}`.
- `Backup` is `{id, source, label, profile, created, files, items}`. `created` is UTC ISO 8601.
- Apply rebuilds the plan from the files on disk, then keeps only `selectedIds`, so the UI never sends values, only ids.
- The mod file belongs to the signed-in account (uuid). The Dev build without sign-in uses the offline player name, like the game. Normal builds without sign-in get "Sign in first".
- Apply and Undo refuse while the game runs or starts. While they run, Play is refused with "Wait for the settings import to finish".

## Settings import UI: 2026-11-20

Step 3 of #332, slimmed down after the first founder test. The launcher import is one click only. The full import (choose items, unchanged and not imported lists, past imports with Undo) lives in the game: Mods → Settings → Import ([plan](plans/2026-11-20-client-importer.md)). Code: `launcher/app.js` (from `importView` to `startImport`), the pure helpers in `launcher/import-ui.js`, the `#import-section` card in `launcher/index.html`, `#import-hint` on the Play page, and the last block of `launcher/style.css`. Tests: `node --test` in `launcher/` (`launcher/test/import-ui.test.js`, also run by CI).

- **Settings, "Import from another client"** (`#import-section`, after the settings form). The launcher runs `import_detect` at start and each time Settings opens, then `import_preview` for each supported client other than vanilla Minecraft. It shows one row (`#import-sources`) for each client that has changes: icon, "Coming from <Client>? Import your settings and play like you always do, with better FPS.", "Import settings" (one click, safe defaults: every item that changes) and "Not now" (hides the row until the launcher restarts). The row shows every state in place, with a short fade and no popups: while it runs the button says "Importing…" and is disabled; on success the row turns green with a check, "Imported N settings from <Client>", a summary such as "Video 3 · Controls 2 · Mods 6 · HUD 12" and "Undo" (one click); on failure it turns red with the reason and "Try again"; after Undo it says "Settings restored" for 4 seconds. The state logic is `rowModel` in `launcher/import-ui.js`. No client with changes: "No other client found on this computer." A small line says "Choose items and see past imports in the game: Mods → Settings → Import." Errors go to `#import-status` in plain words: "Close the game first.", "Sign in first.", "Another import is still running."
- **Removed from the launcher:** the "Choose what to import" plan view, the per-group switches, "Show unchanged" and "Not imported", the "Previous imports" list and the undo confirmation dialog. The `import_backups` command is removed; the game lists backups itself.
- **Client logos.** Each import row shows the client's own logo, read at runtime from the player's own install; we never ship their logos. `mako_import::cached_client_icon` (`crates/mako-import/src/icon.rs` and `pe_icon.rs`) finds the install and returns a PNG. Windows: it looks in `%LOCALAPPDATA%\Programs`, `%LOCALAPPDATA%`, `Program Files` and `Program Files (x86)` for a folder named like the client (lunar, dawn, badlion, labymod) and reads the app icon from the `.exe` whose name has that word (never an uninstaller). The PE resource parser is our own and reads only the resource section (bounds-checked, at most 32 MB read, no panics). Linux: the client's `.desktop` file `Icon=` (an absolute `.png` path, or a hicolor icon up to 256x256, or pixmaps). A PNG must be at most 256x256 and 1 MB or it is ignored. The result is cached as `client-icons/<client>.png` in the Mako config folder. `import_detect` returns it as `icon` (a `data:image/png;base64,...` URL, or `null`). The page only accepts that exact form (`logoUrl` in `import-ui.js`) and falls back to the generic icon when it is missing or fails to load. Extraction never fails the import UI. The in-game Import section keeps the generic shapes: the game UI draws vector shapes and has no small-image path yet, so a logo there is not cheap.
- **First-start hint** (`#import-hint`, Play page, notice style): the same offer text with "Import settings" (small primary) and "Not now" (quiet). "Import settings" imports at once and turns the hint into the result ("Imported 12 settings from Lunar Client") with Undo and Done. Rules, so it is never annoying:
  - It shows at most once. It needs a supported client other than vanilla Minecraft whose preview has at least one change. It is never a modal, and it waits while any dialog is open (quick setup, consent), while the game starts or runs, and while another page is open.
  - The first time it is shown it is marked `shown`. "Not now", "Import settings" and opening Settings while a client is found mark it `dismissed`; a successful import marks it `imported`. It never shows again after any of these.
  - The state is shared with the game: `import-hint.txt` in the Mako config folder (`mako_mods::config_dir()`, next to `options.txt`) holds one word, `open`, `shown`, `dismissed` or `imported` (`mako_import::{load_hint, mark_hint}`). It only moves forward and never leaves `imported`; a broken file counts as seen. The launcher also mirrors it in the preference `import_hint` (serde default `open`). Commands: `import_hint` returns the file state, `import_hint_mark {state}` writes it. `import_apply` marks `imported` itself after a real change.
- **Icons** (`launcher/icons.js`): generic shapes for clients (`moon` Lunar, `sunrise` Dawn, `shield` Badlion, `blocks` LabyMod, `cube` Minecraft), never their logos; `undo`. Minecraft import reads the first of `MAKO_MINECRAFT_DIR`, the standard `.minecraft` and the launcher's own `minecraft` folder that has an `options.txt` (`Env.launcher_minecraft_dir`, set by `import::set_launcher_minecraft_dir`).
- **Browser preview fixtures:** a Lunar, Badlion, LabyMod and Minecraft install with items in all seven groups. `?import=none` for the empty state, `?import=running` for "Close the game first", `?import=signin` for "Sign in first".
- Still missing: Badlion and LabyMod mod settings (need sample files), and an import card in quick setup (#333).

## Minecraft 1.8.9 files download: 2026-11-20

Cause of the checker-texture report: the game reads textures, sounds and language from `versions/1.8.9/1.8.9.jar` and `assets/indexes/1.8.json` plus `assets/objects` of a vanilla install (`MAKO_MINECRAFT_DIR` or the default `.minecraft`). Players who come from Lunar or Feather often have no vanilla 1.8.9, and the game silently fell back to checker textures.

- **Before Play, Singleplayer and the Servers Play button** the launcher calls `ensure_game_files`. It looks for a complete vanilla install first (`MinecraftDir::has_game_files`: the 1.8.9 jar opens and holds `stone.png`, and `assets/indexes/1.8.json` exists). If there is one, nothing is downloaded and nothing changes. If not, it looks at Mako's own folder `<config dir>/minecraft` (next to `preferences.json`). If that is complete too, the game gets it through `MAKO_MINECRAFT_DIR`. Otherwise the download starts and the launch continues by itself when it finishes. One click, no dialog when nothing is missing. Dev builds with the `checker` preference skip all of this.
- **Download** (`crates/mako-launcher/src/download.rs`): the version manifest `piston-meta.mojang.com/mc/game/version_manifest_v2.json`, then the 1.8.9 version json, the client jar, the asset index, and every asset object from `resources.download.minecraft.net`. Only HTTPS hosts of Mojang are accepted (redirects too). Every file is checked against the SHA-1 and size in Mojang's metadata, written to a temp file and renamed, retried once, and skipped when a verified copy is already there, so an interrupted download resumes by running it again. Four objects download at a time. Asset hashes must be 40 hex characters, so no path from the metadata can leave the folder. Limits: 256 MB jar, 128 MB per object, 262,144 objects. Mako never redistributes these files.
- **Layout** (same as vanilla): `versions/1.8.9/1.8.9.jar`, `versions/1.8.9/1.8.9.json`, `assets/indexes/1.8.json`, `assets/objects/<2 hex>/<hash>`. A marker `versions/1.8.9/.mako-complete` is written after the last object. The player's `.minecraft` is never touched. Screenshots and resource packs in the fallback case live in Mako's `minecraft` folder.
- **Passing the folder:** `ClientProcess::launch` sets `MAKO_MINECRAFT_DIR` on the game process (and on the Quick setup benchmark) only when Mako's own folder is used.
- **UI:** the Play button reads "Downloading… 42%". The bottom-left corner shows "Downloading Minecraft 1.8.9 files… 42%" with a stop button (Cancel). On an error the corner shows the reason and "Retry". Browser preview: `?files=downloading`, `?files=failed`.
- **The game** (release builds): if the files are still missing it logs a clear message and exits with code 78 instead of showing checker textures. The launcher turns code 78 into "The Minecraft 1.8.9 files are missing. Press Play to download them." `--checker`, `--benchmark` and Dev builds are not affected.
- **Overlap with PR #350** (1.21.11 downloader): `download.rs` keeps the module shape, type names (`VersionDownloader`, `VersionInstaller`, `DownloadEndpoints`, `Progress`) and the command `cancel_download`. This version adds parallel objects, one retry, a redirect allow-list and a completion marker. The two need a manual merge in `download.rs`, `main.rs` and `build.rs`.
- **Tests:** `cargo test -p mako-launcher download` (local 127.0.0.1 server, never the network): metadata parsing, SHA-1 and size rejection, retry, unsafe hashes, untrusted URLs, cancel, and "an existing valid install is preferred". `cargo test -p mako-assets install`.
- `tools/test-launcher.py` now needs the 1.8.9 files in the default `.minecraft` (or `MAKO_MINECRAFT_DIR`), otherwise Launch starts the download first.

## Quick setup modes (2026-11-20)

The Optimize dialog has no target FPS. The player picks one of three modes with one click, then presses Start. The last mode is stored as `quick_setup_mode` (`max`, `balanced`, `power_saver`) and preselected the next time. The result is one plain sentence with a smaller details line (mode, graphics API, settings). The winning graphics API is saved as the player's choice only when it is not the one automatic starts with. Every mode writes `maxFps:260` (unlimited) and `enableVsync:false` (2026-12-30). Undo restores every changed line to what it was before the first run since the last Undo, also after several runs. A run in `Fifo` or `FifoRelaxed`, or within 3% of the refresh rate, counts as held by the screen: the result says the real speed is unknown, and Balanced does not lower the graphics because of it. **Copy report** on the result and error screens copies the hardware, the runs and the errors, with paths removed.

- **Max performance** (default). Tests every graphics API once with the floor settings (render distance 8, Fast graphics, smooth lighting min; constants `MIN_RENDER_DISTANCE` and `MIN_SMOOTH_LIGHTING`). The API with the highest FPS wins; any API within 5% of the best FPS can win on better 1% lows.
- **Balanced.** The best-looking settings that hold 2x the monitor refresh rate (240 FPS if the refresh rate is unknown).
- **Power saver.** Tests every API with the lightest settings (render distance 6, Fast graphics, smooth lighting off) and picks like Max performance.

**When it is offered (2026-12-08).** Quick setup runs only after sign-in (dev builds count as signed in) and once the Minecraft 1.8.9 files are on disk (`game_files.present` in the state, true when the files exist or the dev checker mode skips them), because tests without textures pick the wrong graphics API. The first-run offer is not marked as offered while these are missing. The launcher offers it later, once, when they become true. It follows the import hint rules: it waits while any dialog is open, while a launch or download is in progress, while the game runs, and while another page is open. The Optimize button in Settings is disabled until the same conditions are met and says why in its tooltip.

Test runs use `mako-client --benchmark --quick-setup --step "<text>"`. `--quick-setup` forces full screen (the player's own fullscreen mode, on the monitor the window opens on), ignores all keyboard, mouse and touch input, does not grab the cursor, and draws "Optimizing for your PC... please don't touch" with the step text. Esc exits with code 3, which the launcher treats as Cancel. One game process runs per test, because the video settings and frame limit are read at start. Every benchmark run, including these, measures the game alone: no frame limit (the player's `maxFps` is ignored, VSync is off), none of the player's mods and no Peakstone mods (since 2026-12-01; before, the default 120 FPS limit capped every run and the player's mods ran too). Max performance and Power saver need exactly one process per graphics API, which is the minimum. Balanced still needs follow-up runs on the winning API and starts a new process for each.

## Delta updates: 2026-11-23

Issue #409. A beta fix often changes only `mako-launcher.exe` or only `mako-client.exe`, but the full NSIS installer carries both. The launcher now downloads only the files that changed, and keeps the full signed installer as the fallback.

### Where it applies

- Only the Windows per-user NSIS install. The install folder is the folder of the running `mako-launcher.exe`.
- The Linux AppImage is one file, so per-file updates would not save anything; it keeps the full signed update. The portable zip and dev installs never self-update.
- Whole-file replacement, no binary patches.

### Signed file list

For each platform the release publishes `files-<target>.json` (for example `files-windows-x86_64.json`) and links it from `latest.json`:

```json
"windows-x86_64-nsis": {
  "url": "https://<base>/<version>/MakoClient-<version>-windows-x64-setup.exe",
  "signature": "<minisign signature of the installer>",
  "files": {
    "url": "https://<base>/<version>/files-windows-x86_64.json",
    "signature": "<minisign signature of files-windows-x86_64.json>"
  }
}
```

The list itself:

```json
{
  "format": 1,
  "version": "0.4.0",
  "target": "windows-x86_64",
  "files": [
    { "path": "mako-launcher.exe", "size": 123, "sha256": "<64 hex>", "url": "file-<sha256>" },
    { "path": "mako-client.exe", "size": 456, "sha256": "<64 hex>", "url": "file-<sha256>" }
  ]
}
```

- The signature covers the exact bytes of the list, with the same minisign key as the installers (the public key compiled into the launcher). The launcher checks it (`minisign-verify`, prehashed signatures only) before it parses the list. No signature, a bad signature or another key: the list is rejected.
- `version` must equal the version Tauri accepted from `latest.json`, and `target` must equal the running target. A list signed for another version or platform is rejected, so an old signed list cannot be replayed.
- The launcher looks the list up with the architecture-qualified target from `tauri_plugin_updater::target()` (`windows-x86_64`), first under `<target>-nsis`, then `<target>`. It does not use `Update.target`: without an explicit updater target that field holds only the operating system (`windows`), which would never match the release keys. The updater builder itself still uses Tauri's default target and the endpoint placeholders.
- `path` is relative to the install folder, `/`-separated, without `..`, `.`, empty parts, drive letters, Windows-reserved characters, a trailing dot or space, or the `.mako-update` folder; paths must be unique ignoring case. At most 256 files, each at most 512 MiB. `url` is resolved against the list URL and must be https.
- Every file the install needs is listed, changed or not. A listed file that is missing locally makes the delta unusable (the full installer then repairs the install).

### Download, check, swap

1. Tauri checks `latest.json` as before (https, newer version only).
2. The launcher fetches the list (at most 1 MiB), checks the signature, version and target.
3. It hashes each installed file (SHA-256) and selects those whose size or hash differ.
4. It downloads only those into `<install>/.mako-update/v<version>/`: each file goes to `<name>.part`, is size-limited while streaming, hashed, compared with the signed size and hash, flushed, and only then renamed into the staging folder. A failed, short, oversized or wrong file is deleted. Files already staged and still matching are not downloaded again after an interruption. Each `.part` name carries the process id and a counter, so two downloads into the same folder never share a temporary file. A download never removes anything outside its own `.part` files: the journal, `backup/`, `trash/` and staging folders of other versions stay. All `v*` staging folders are removed only after a successful swap.
5. "Restart to update" rechecks every staged file against the signed hash and writes a journal (`.mako-update/journal.json`, state `swapping`, with the list of files and their hashes). It then copies the running launcher to `.mako-update/helper-<pid>-mako-launcher.exe`, starts that copy with `--mako-delta-helper finish <install> <launcher path>` and exits. The helper holds `.mako-update/helper.lock`, rechecks the staged hashes, and for each file: copies the installed file to `.mako-update/backup-copy/`, renames the complete copy into `.mako-update/backup/`, then renames the staged file over the installed one. It marks the journal `done`, removes the lock and starts the installed launcher. If any step fails, it renames the backups back over the installed files and drops the journal.
   - Why a helper: Windows lets a process rename a running executable (the source of a rename) but not replace or delete it (the target of a rename), because the loaded image keeps the file open. The old swap therefore had to move the running launcher away first, which left no `mako-launcher.exe` at the shortcut path if the PC lost power between the two renames, and the recovery code lived in the missing file. Now the launcher is never moved away. Each installed path is replaced with one rename-over (`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`, which `std::fs::rename` uses), done by the helper after the old launcher has exited, so it always names a complete old or new file. Until the old process has exited, the rename fails with access denied or a sharing violation; the helper retries for up to 60 seconds.
   - A start while the lock is younger than 2 minutes exits at once, because the helper will start the launcher. An older lock is treated as a crashed helper.
6. The new launcher marks the journal `starting` when it starts and removes the journal and backup once the window has loaded its state (`get_state`). If a start never gets that far, the next start finds `starting` and rolls back. A journal still in `swapping` (crash or power loss mid-swap, or a helper that never ran) is also rolled back on the next start. A rollback is done by a helper too: the launcher copies the backed-up old launcher (or itself, if the launcher did not change) to a helper file, starts it with `--mako-delta-helper roll-back ...` and exits; the helper renames every backup over the installed file and starts the restored launcher. If the helper cannot be started, the launcher tries the rollback itself and restarts. Old helper copies are removed on a later start. A journal for versions other than the running one (for example after a manual reinstall) is dropped without restoring. Before a rollback restores anything it writes the version it undoes to `.mako-update/failed-version`. Automatic checks then show that version as available but do not download it again. Pressing Check for Updates retries it with the full signed installer only, never the delta. A newer version is handled normally. The file is removed when that version starts and confirms, or when it starts after a full install. A rollback caused by an unreadable journal does not know the version and records nothing.

### Fallback

Any delta failure (no `files` entry, bad signature, version or target mismatch, invalid list, missing local file, nothing changed, network error, size or hash mismatch, disk error) is logged and the launcher downloads the full installer through the Tauri updater, with the same signature and `requireSignedVersion` checks as before. A failure while swapping is undone and reported; the next check tries again.

The delta path does not run the NSIS installer, so the version shown in Windows "Installed apps" stays at the last version installed by the full installer until the next full update. Shortcuts and the uninstaller keep working because file names do not change.

### What the release pipeline must produce

For every Windows release, in `<base>/<version>/`:

- The signed NSIS installer and its `.sig` (unchanged; this is the fallback and the first install).
- One `file-<sha256>` copy of every installed program file, with the exact bytes NSIS installs. `mako-client.exe` is the build output. `mako-launcher.exe` is not: the Tauri bundler stamps `__TAURI_BUNDLE_TYPE_VAR_NSS` over the `__TAURI_BUNDLE_TYPE_VAR_UNK` marker only in the copy it packs into the installer and then restores the build output. `tools/release-files.mjs --nsis-main mako-launcher.exe` applies the same stamp before hashing, so a launcher installed by a delta update still detects the NSIS bundle and can self-update again. It refuses a file without the marker. Each must fit the 25 MiB per-file limit of the update host; the script skips delta updates for a release otherwise.
- `files-<target>.json` listing every installed file with its size, SHA-256 and `file-<sha256>` URL, and `files-<target>.json.sig`, made with `cargo tauri signer sign` and the same private key as the installer.
- `latest.json` with a `files` object (`url`, `signature`) inside each NSIS platform entry.

`tools/package-launcher-windows.ps1 -Release` does all of this (`tools/release-files.mjs` writes the list and file copies, then signs the list; `tools/release-manifest.mjs --files` links it). `tools/release-manifest.py` accepts the same `--files` option. Upload order stays: all files first, `latest.json` last, so no client sees a list whose files are not there yet. `tools/publish-updates.ps1` also mirrors the file list and files of the other live channel.

### Tested

- Unit tests (`cargo test -p mako-launcher`, `delta::tests`): signed list accepted; rejected with another key, after a one-byte change, with a missing or garbage signature, for another version or target; unsafe paths, duplicate paths and plain http file URLs rejected even when signed; only changed files are selected and downloaded; missing local file and already-current install refuse the delta; hash mismatch, wrong size and oversized downloads leave nothing staged and nothing replaced; an interrupted download leaves no `.part` file and the retry fetches only the missing file; every delta error leads to the full download; the staging swap installs the new files, confirms and cleans up; a staged file changed before install is refused; a swap failing halfway is undone; a crash mid-swap, an unconfirmed start and an unreadable journal roll back; a swap cut after any of its steps leaves every installed file complete (old or new bytes, never missing) and rolls back; a live helper lock stops a second start from rolling back; helper arguments are parsed strictly; a rolled-back version is remembered until it runs and only a manual check retries it, with the full installer; an old channel's download keeps the active stage, journal and backup; a journal for unrelated versions is dropped; the release manifest's file list is found with Tauri's default updater target (`update::tests`); the packaged NSIS launcher carries the NSIS bundle marker (`node --test tools/release-files.test.mjs`); the HTTP fetcher streams from a local server and enforces the size limit.
- The release scripts were run with throwaway files (`release-files.mjs`, both manifest generators). Not run: the PowerShell scripts, `cargo tauri signer sign`, and the delta path on a real Windows install, since no Windows machine was available. In particular the helper hand-off (starting the helper copy, the rename-over retry while the old launcher exits, and the NSIS-stamped launcher keeping self-update) is covered only by unit tests on Linux, where rename-over of a running file always succeeds.
- **Singleplayer and Benchmark removed.** Both buttons and their `launch_singleplayer` and `launch_benchmark` commands are gone; the launcher always starts the client for multiplayer. Singleplayer stays reachable from the game's title screen, and the benchmark runs with `--benchmark` from the command line.
- **Version picker (2026-11-19).** The separate version bar is gone. Play is a split button: the main part starts the game and shows the selected version under "PLAY"; an arrow segment on its right (`#game-version`) opens the version list above the button, as wide as the button. The arrow points up while closed and down while open.
- **Scales with the window (2026-11-19).** The Play block size follows the window: `--play-w: clamp(20rem, 26vw, 32rem)` and `--play-h: clamp(3.5rem, 7.5vh, 5.25rem)`; the icon, label, version line and arrow are sized from `--play-h`. At 1920x1080 the button is about 500x81 px instead of 300x56 px.
- **Calmer scene (2026-11-19).** `tools/render-launcher-art.mjs` no longer draws the Milky Way band or the baked meteor, and draws 150 instead of 340 stars; `ocean.png` is regenerated. `scene.js` twinkles 20 instead of 36 stars and keeps one drifting cloud instead of three. The moon, sea, lighthouse, boat and fin stay.

Validation: launcher built and run on Windows 11 at 1180x780; browser preview at the same size. `cargo clippy -p mako-launcher --all-targets -- -D warnings` and `cargo test -p mako-launcher` (43 passed, 1 ignored) pass. Not checked: narrow windows, the starting and running button states, and WebKitGTK on Linux.

## Saved servers, news cards and a fuller scene: 2026-11-19

- **Saved servers under Play.** Up to three servers from the game's `servers.json` appear as rows under the Play button: server icon (the favicon the game saved, or a generic server icon), name and live player count with a green dot, or "Offline" with a red dot. The latency is in the tooltip. Clicking a row starts the game with `--connect <address>` through the new `join_server` command (same sign-in rule as Play). Without saved servers one quiet row says "No saved servers yet" and opens the Servers page. New commands: `saved_servers`, `ping_server`, `join_server`; `mako-launcher` now depends on `mako-protocol` for the status ping.
- **News cards.** "What's new" shows three cards with our own pixel art (`isle`, `dusk`, `storm`), a small tag, a title and two lines of text: the current launcher release (opens the changelog), the in-game server browser (opens Servers) and Peakstone Mods (opens Mods). Only real, shipped or announced features.
- **Fuller scene.** The art has a soft Milky Way again (narrower, smoother, at half the old strength, 90 extra faint stars) and 230 stars; the scene layer twinkles 28 stars and drifts two clouds. This sits between the busy 2026-11-15 scene and the bare 2026-11-19 morning version.
- Also removed the stale `launch_singleplayer` and `launch_benchmark` entries from `build.rs` and `capabilities/main.json`.

Validation: `cargo clippy -p mako-launcher --all-targets -- -D warnings` and `cargo test -p mako-launcher` (45 passed, 1 ignored; new tests for address validation, the saved-server loader and `--connect` arguments). The real launcher on Windows 11 read a test `servers.json` (via `MAKO_CONFIG_DIR`) and showed a local status responder as "1,337 online" and an unreachable address as "Offline". Browser preview at 1180x780 and 1920x1080 with `?servers` (sample rows, preview only) and without (empty state); the news cards open the changelog and the Servers page; no console errors. Not checked: joining a real server from a row (needs sign-in and a running server), narrow windows below 1180 px, and WebKitGTK on Linux.

## Top tabs, hero card and panels: 2026-11-21

The icon-rail layout from earlier the same day was reverted (the founder found the rail odd). From three static concepts the founder picked the one with tabs at the top and asked for PLAY on the left and a better scene.

- **Top bar.** Mark and "MAKO" on the left; Play, Mods, Servers and Settings as one segmented control in the middle (the Servers tab is new); badge, account and window controls on the right. The wordmark had picked up a broken size (`calc(var(--play-h) * 0.32)` outside `.hero`); it is a fixed 1 rem again.
- **Hero card.** The ocean banner keeps its rounded card with no title on it. Bottom left: the PLAY split button: "PLAY" in the brand font with a small line under it, the Mako mark (white) and "Mako Client 1.8.9" (`#launch-version`, from the selected version), like the line on Lunar Client's launch button; the arrow segment opens the version list. The shade is lighter (bottom 70%, left 45%) and the art may lose at most 30 rows at the top (`data-top="30"`, focus `240,110`) so the moon is not cut off.
- **Panels.** `.play-row` holds two `.panel`s under the card: "Your servers" with the saved count (`#servers-note`) and rows with icon, name and live player count, and "What's new" with three cards (art on top, tag, title, one line of text).
- **Scene.** The sky gradient gets two lighter blues and a glow along the horizon, so the hills and the lighthouse stand out from the sky.

Validation: browser preview at 1180x780 and 1920x1080 with sample servers; real launcher on Windows 11. Not checked: the account menu when signed in, narrow windows, and WebKitGTK on Linux.

### Version cards and frameless tabs (2026-11-21)

- The arrow next to PLAY opens a centred dialog ("Choose a version", dark blurred backdrop, close button, Esc closes) with a grid of version cards that wraps for many versions (replaced the small panel above the button the same day). One card per version, like the version grid on Lunar Client: our own pixel art on top (1.8.9: `peaks`, 1.21.11: `isle`, others `dusk`; Lunar's official Minecraft key art cannot be used), then "Mako <version>", the summary and a check (selected) or play icon. Versions that are not available yet are dimmed with a "Coming soon" tag. Art height follows the window (`clamp(7rem, 26vh, 12.5rem)`).
- The tabs in the top bar have no frame around them any more; only the active tab keeps its filled pill.
- PLAY and the version line inside the button are aligned to the left.
- The version dialog is a solid box (`--surface`, 18 px corners) over the dark backdrop.

### Three version lines and exact versions (2026-11-24)

- The catalogue lists 1.8.9, every 26.x and every 1.21.x release (18 in total), taken from Mojang's public version manifest. Only 1.8.9 is available. `protocol` is optional: releases without a verified number have none, and the earlier unverified numbers and summaries for 1.20.6, 1.16.5, 1.12.2 and 1.7.10 are gone.
- The dialog shows three cards: 1.8.9, 26.x and 1.21.x. A card opens its line: the picture on the left and, on the right, the game settings (1.8.9, which is selected at once) or the plain two-column list of exact versions under one "Coming soon" heading (26.x, 1.21.x; not selectable yet). No boxes or pills around rows; a value is plain text that opens a menu. The heading with Back and Close stays visible while scrolling.
- The dialog is up to 84 rem wide with cards that follow the window height (`--art-h: clamp(14rem, 56vh, 38rem)`). Checked at 1024x640, 1180x780 and 1920x1080 without scrolling.
- Cards use our own art only. Official Minecraft version art stays out of the launcher (no Mojang assets). Replaced on 2026-12-30, see [Versions from our server](#versions-from-our-server-2026-12-30).

Validation: `cargo clippy -p mako-launcher --all-targets -- -D warnings`, `cargo test -p mako-launcher` (45 passed, 1 ignored), browser preview at 1280x800 and 1024x640 (both steps, arrow keys, Back, Close, unavailable versions stay unselected). `tools/test-launcher.py` follows the new markup but was not run (Linux only).

### Game settings (2026-11-24, moved to the Settings page 2026-12-02)

- **Start in** (`start_server`): the title screen or one of the saved servers; PLAY then adds `--connect`. **Graphics API** (`graphics_api`): Auto, or DirectX 12 and Vulkan on Windows, Vulkan and OpenGL on Linux (hidden on macOS); adds `--backend`. **Launcher while playing** (`keep_open`): hide or keep open. **Vertical sync** and the Dev-only checker textures moved here from the Instance settings dialog, which is gone. On 2026-12-02 Start in, Launcher while playing and Vertical sync moved to the Settings page, group "Game"; Graphics API lives in Settings, Video (`#graphics-api`) and the version dialog no longer has its own copy. The Dev-only checker textures switch is only in Settings. The Play page link is now "Game Settings" and opens the Settings page.
- Settings apply to the game, not to one version. FOV, render distance and the rest stay in the game's own options. Invalid saved values are dropped on load.
- `tools/test-launcher.py` expects the Servers tab (missing since 2026-11-21).

Validation: clippy and `cargo test -p mako-launcher` (46 passed, 1 ignored); browser preview at 1024x640 and 1180x780, all three choices saved and shown again; `mako-client --smoke --checker` with `--backend dx12` and `--backend vulkan`. Not checked: PLAY straight into a server and keeping the launcher open with a running game (needs a sign-in or a game window), and Linux.

## Eda's design on main: 2026-11-25

Design by @edaontop (branch `ui/launcher-eda`, merged onto main with all main features kept). Where things live now:

- **Play.** Hero card with the PLAY split button bottom left (version line "Mako Client 1.8.9" under it; the arrow opens the version dialog). Singleplayer is not in the launcher (removed 2026-11-25 after the founder's UI review); it opens from the game's title screen. Demo and Practice stay removed. Client Log and Instance Settings are bottom right; Game Settings opens the Settings page. Under the card: "Your servers" and "What's new". Status lines (running, Minecraft files download) sit top left of the card. When the beta gate is on, it replaces PLAY and Singleplayer.
- **Version dialog.** Three cards (1.8.9, 26.x, 1.21.x); only 1.8.9 is playable. The 1.8.9 detail shows only the poster. Game settings are on the Settings page: group Game has Start in (`start_server`: title screen or a saved server; PLAY then adds `--connect`), Launcher while playing (`keep_open`) and Vertical sync (`vertical_sync`, sends `--no-vsync` when off; the in-game VSync option still applies); Graphics API (`graphics_api`, sent as `--prefer-backend`, dropped in safe mode) is in Settings, Video; Checker textures (Dev builds) is in Settings.
- **Unchanged from main, same place.** Settings (Optimize for your PC, Graphics API, privacy, update, import, About), Mods list, first-run dialogs (usage statistics consent, settings import, Quick setup), safe mode banner, crash dialog, account drawer, delta updates, beta gate.
- **Rust.** `servers.rs` (saved servers, address validation, ping) and the commands `join_server`, `saved_servers` and `ping_server` are new. `process::Start` has a third value, `Join(address)`. Preferences gain `start_server`, `keep_open` and `vertical_sync`. The version list now has the 26.x and 1.21.x releases as "coming soon" and `protocol` is optional.
- 2026-11-25: the founder removed the Singleplayer pill again. `launch_singleplayer` and `Start::Singleplayer` are gone; Singleplayer opens from the game's title screen.

## Hero picture and saved servers in the launcher: 2026-11-25

From the founder's UI review of PR #519.

- **Hero picture.** The animated moon and lighthouse scene (`scene.js`, the canvas over the ocean art) is gone. The Play hero card now shows one of our own static pictures, framed by `fitArt` at a whole-number pixel scale, with a soft shade at the bottom and both sides so PLAY and the bottom-right links stay readable. The list of hero pictures is `HEROES` in `launcher/heroes.js` (id, name, art, focus point in art pixels, optional `top`); `DEFAULT_HERO` picks one and `heroById` falls back to it. A later launcher themes feature can add a picker on top of this list; there is no picker UI yet.
- **Default: `ocean`.** The night ocean is bold and readable at small and large sizes and leaves room for PLAY.
- **Saved servers in the launcher.** The Servers page lists every saved server from the game's `servers.json` (name, address, player count) with Join, Edit and Remove. "Add server" opens a name and address form; Remove asks first. "Your servers" on Play still shows the first three, and its empty state "No saved servers yet" has an "Add server" link. The commands are `add_server(name, address)`, `edit_server(index, current, name, address)` and `remove_server(index, current)`; each returns the new list. `index` is the entry's position in the file and `current` its address, so a list that changed in the meantime is not overwritten by mistake.
- **Same data as the game.** The launcher writes the game's own `servers.json` as JSON entries and keeps the fields it does not edit (`icon`, `packs`). Limits follow the game: 4096 servers, names up to 32 characters, addresses up to 128 characters and the launcher's address check. A damaged file is never replaced. The launcher refuses to change the list while the game is starting or running (the game keeps the list in memory and would write it back) or while a settings import runs, and it writes a temporary file and renames it over `servers.json`.
## Minimal hero: 2026-11-25

- **Hero background.** The founder disliked the pixel moon and shark pictures, so the Play hero card and the Servers and Mods strips are now drawn in CSS only: dark navy, a soft brand-blue glow and faint grain, no picture. `HEROES` in `launcher/heroes.js` has `glow` (default), `grid` and `plain`; `?hero=<id>` selects one in the browser preview. The old art files stay for the news cards and dialogs.

## Reef hero and centred PLAY (2026-12-08)

- **Hero background.** The Play hero card shows the founder's underwater reef picture (made with Gemini from the founder's prompt, with two Mako players; source 2720x1530). It ships in three sizes, `reef-1920.webp`, `reef-2720.webp` (the source size) and `reef-3840.webp` (Lanczos upscale with light sharpening), and media queries on window width and device pixel ratio pick the smallest one that is not stretched on the player's display. It is a smooth picture, so `[data-art="reef"]` uses `background-size: cover` and normal image scaling instead of `fitArt`. `reef` is the first entry in `HEROES` and the default; `ocean`, `glow`, `grid` and `plain` stay selectable with `?hero=<id>`.
- **A living reef.** The picture drifts and zooms very slowly (38 s, at most 4%), soft light rays sway over the top, and 12 bubbles rise through the card. All of it is CSS on `.banner-art::before` and the `.reef-life` layer (transform and opacity only, so the GPU composites it), shown only for the `reef` hero and stopped with `prefers-reduced-motion`. It pauses while the window is being moved (`data-moving` on the body, cleared 300 ms after the last move event), and the light rays use normal blending instead of `screen`, because dragging the window stuttered on the founder's 240 Hz monitor. The picture is the founder's second Gemini version, with a Santa hat on both players.
- **PLAY in the middle.** The PLAY split button sits in the centre of the hero card, between the two players. It is about 30% larger than before (`--play-h` and the button width), at the founder's request. Client Log and Game Settings stay bottom right, status lines top left.

## Top bar wordmark (2026-11-29)

The top bar reads "MAKO CLIENT", with "Client" in `--accent-bright`, like the in-game logo. The account button no longer shows the Microsoft logo.

## Linux release from CI (2026-11-29)

Since 0.2.0 releases are built by `release-slint.yml` ([Slint launcher: packaging](#slint-launcher-packaging-2026-12-14)). The two workflows below still build the Tauri launcher, but only by hand: a published release no longer starts them, because they would replace the new files under the same names.

The `Linux release` workflow (`.github/workflows/release-linux.yml`) builds AppImages on GitHub-hosted `ubuntu-22.04` and `ubuntu-22.04-arm` runners (glibc 2.35, so they run on older distros) with `tools/package-launcher-linux.sh --unsigned` and attaches `MakoClient-<version>-linux-x86_64.AppImage` with `SHA256SUMS-linux`, and `MakoClient-<version>-linux-aarch64.AppImage` with `SHA256SUMS-linux-aarch64`, to the release. It runs when a release is published, or by hand: `gh workflow run release-linux.yml -f tag=v0.1.14` (builds the branch it runs on; without `-f tag` the AppImages stay as workflow artifacts).

The `Windows ARM64 release` workflow (`.github/workflows/release-windows-arm.yml`) builds the Windows on ARM (Snapdragon) installer on a `windows-11-arm` runner with `tools/package-launcher-windows.ps1 -Installer` and attaches `MakoClient-<version>-windows-arm64-setup.exe`, the portable zip and `SHA256SUMS-windows-arm64` when a release is published. It is unsigned like the AppImages, so it does not update itself; the x64 installer stays the founder's signed build. A pull request that changes the workflow builds it once as an artifact. Players install with `curl -fsSL https://makoclient.com/install.sh | sh` (`web/install.sh`). `https://makoclient.com/download/linux` redirects to the newest AppImage.

## Linux self-update (2026-12-02)

Until 0.1.16 no Linux build updated itself: CI built the AppImages `--unsigned` (no updater), `latest.json` on `updates.makoclient.com` lists only Windows, and `install.sh` unpacked the AppImage, which the updater cannot replace.

- **Key.** Linux updates have their own key pair. The private key is the secret `MAKO_LINUX_UPDATE_KEY` in the GitHub environment `linux-release`, which only `v*` tags may use; it was generated on the founder's laptop, piped into the secret and shredded, so no copy exists outside GitHub. The public key is `tools/linux-update.key.pub`. The Windows key on the founder's PC is separate and unchanged, so this key cannot sign a Windows update. Anyone who controls the repository's workflows on a `v*` tag could sign a Linux update; protect the GitHub account with 2FA. To rotate: generate a new pair, replace the secret and the `.pub` file; players then have to reinstall once.
- **Build.** `release-linux.yml` builds signed AppImages (`tools/package-launcher-linux.sh --skip-manifest` with the key from the environment) whose update endpoint is `https://github.com/<repo>/releases/latest/download/latest-linux-{{arch}}.json`. It writes `latest-linux-x86_64.json` / `latest-linux-aarch64.json` with `tools/release-manifest.py --name ... --url ...` (artifact URL on the release) and uploads the AppImage, its `.sig` and the checksums first, the manifest last. The job fails if the tag does not match the version in `tauri.conf.json`. Running it by hand needs `--ref <tag>`, because the environment refuses branches.
- **Feed.** The feed is the newest non-prerelease GitHub release. Between publishing a release and the Linux job finishing (about half an hour) that release has no manifest, so a Linux launcher that checks then gets a 404 and shows "Could not reach the update server." until its next check.
- **Install.** `install.sh` keeps the AppImage as one file, `~/.local/share/mako-client/MakoClient.AppImage` (the icon is copied out once), and `~/.local/bin/mako-launcher` runs it with `APPIMAGE` set, so the updater replaces that file. Without `/dev/fuse` and `fusermount` it sets `APPIMAGE_EXTRACT_AND_RUN=1` (the AppImage unpacks to a temporary folder on each start; Tauri then logs a warning that it is not mounted, and the update still targets `APPIMAGE`).
- **Players on 0.1.16 or older** run unsigned builds and have to run `install.sh` once more after the first signed release; after that the launcher updates itself. The dev install (`tools/install-launcher.py`) still never updates itself.
- Tested: `install.sh` against a stub `curl` and a fake AppImage (file layout, wrapper, `APPIMAGE` path, desktop entry); `release-manifest.py` with `--name` and `--url`. Not tested yet: a real signed CI build and an update from one signed release to the next.
- **Client environment (#141).** The AppImage's `AppRun` and the GTK hooks set `LD_LIBRARY_PATH`, `XDG_DATA_DIRS`, the GDK/GIO/GSettings variables and others to point into `$APPDIR` (bundled Ubuntu 22.04 libraries). The client only needs the system libraries, and with the bundled ones the system Mesa driver crashed after entering a world on Arch. When `APPDIR` and `APPIMAGE` are both set, `appimage_env.rs` strips the AppImage's environment before the launcher starts the client (play and quick setup): entries inside `$APPDIR` are removed from path lists, variables whose value is inside `$APPDIR` are removed, and `APPDIR` and `APPIMAGE` are removed. The client binary ships as a plain resource inside the AppImage and is started by absolute path.

## Mods page as a Peakstone browser (2026-12-02)

- **Banner.** The top of the Mods page is a Peakstone banner: the official Peakstone art from peakstone.app in `launcher/assets/peakstone/` (`summit-night.png`, the pixel mountain with the flag under a starry sky, as the pixelated background; `icon.svg`, the logo), the name "Peakstone", a one-line tagline and the "Add mod" button. `hero.png` and `stars.png` are kept there but not used yet. The old picture strip and the "Built-in mods: Right Shift in game" hint are gone.
- **One list of rows.** Catalog mods and mods the player added are one list (no card grid). Each row has the icon (the mod's own icon, or its first letter on a neutral tile), name, author, summary, tags (categories, then permissions) and the install state with its button (Install, Update, Remove, or "Not for <version>").
- **Filters and sort.** Search (name, summary, author, id, categories), Show (All mods, Installed, Not installed, Updates available), Category (only when some mod has categories) and Sort by (Peakstone order, Name A to Z, Name Z to A, Author, Installed first). They use only fields the catalog gives: `name`, `summary`, `author`, `categories`, `permissions`, `version`, `installed`, `local`, `has_icon`. The catalog has no dates, downloads or ratings, so there is no "newest" or "popular" sort and no counts other than the number of mods.
- **States.** "Loading mods..." before the first answer, "Peakstone is offline. Your own mods still work." when the catalog is unreachable, "No mods yet." and "No matches." The browser preview uses the same code with sample mods.
- **Code.** Pure filter and sort logic is in `launcher/mods-ui.js` (`allMods`, `filterMods`, `sortMods`, `categoriesOf`, `stateText`, `countText`), tested in `launcher/test/mods-browse.test.js`.

## Packs page: resource packs from Modrinth (2026-12-03)

- **What.** A Packs tab next to Mods lists resource packs for Minecraft 1.8.9 from Modrinth (`/v2/search` with the facets `project_type:resourcepack` and `versions:1.8.9`, 20 per page). Search, Sort by (Best match, Most downloads, Most follows, Newest, Recently updated), Previous and Next, and Show Installed. Each row shows the icon, title, author, description, downloads and the pack's license in words (`LicenseRef-All-Rights-Reserved` reads "All rights reserved", other `LicenseRef-*` ids read "Custom license", unknown ids are shown as they are). There are no links out of the launcher.
- **Install.** The launcher asks Modrinth for the pack's 1.8.9 versions, takes the newest, and its primary file (else the first `.zip`). It downloads only from `https://cdn.modrinth.com/`, refuses files over 2 GB (from the listing and while downloading), shows the percent downloaded, gives up only when the transfer stalls, checks the SHA-512 (else SHA-1) and writes to a temporary file in the pack folder before renaming it. The file name is Modrinth's, cleaned by `mako_assets::pack_file_name` (also used by the in-game download screen): colour codes are removed, characters a file system refuses become `_`, no folders, no `..`, no device names, at most 99 bytes, must end in `.zip`; if the player already has a file with that name, the new one gets ` (2)` and so on. The pack folder is `resourcepacks` in the Minecraft folder the game uses (an existing install, else the launcher's own `minecraft` folder).
- **Installed and Remove.** `modrinth-packs.json` beside the launcher's settings maps the Modrinth project id to the file the launcher wrote. Remove deletes only that file; packs the player added by hand are never listed or touched. The player still turns a pack on in the game (Options, Resource Packs).
- **Icons.** The launcher fetches icons itself (only from `cdn.modrinth.com`, at most 512 KB) and gives the page a `data:` URL, so the CSP stays `img-src 'self' data:`.
- **Offline.** "Modrinth is offline. Packs you installed still work." The Installed view works offline.
- **Code.** `crates/mako-launcher/src/packs.rs` (tests in `packs_tests.rs` use a fake network), commands `pack_search`, `install_pack`, `remove_pack` and `pack_icon` in `main.rs`, page helpers in `launcher/packs-ui.js` (tested in `launcher/test/packs-ui.test.js`).

## Settings redesign (2026-12-08)

- **Layout.** A narrow side menu on the left (Game, Performance, Privacy, Updates, Import, About, and the launcher version at the bottom). A click scrolls to the section and the active item follows the scroll. On the right is one column, at most 760 px wide. Under 900 px the menu shows only icons; under 760 px it sits above the sections.
- **Sections.** Each section has a small muted title above one soft box (`--surface`, 1 px border, 14 px radius). Rows are 56 px high and split by a thin line.
- **Rows.** A row shows only the setting name and a small "i" icon. The old description text is in the icon's tooltip (`info-tips.js`), on hover and on keyboard focus. Choices with 4 or fewer options are segmented buttons (built from the real `select` in `app.js`; with more options, for example many saved servers, the `select` shows instead). Toggles are blue when on and grey when off.
- **Performance.** "Optimize for your PC" shows the last result as muted text (for example "Vulkan · 1,240 FPS") and a "Run again" button; it says "Optimize" until a run has finished. It is still disabled until you are signed in and the game files are present.
- **Privacy.** Three toggles, then "See everything we send" (opens the full list) and "Turn off all reports".
- **Hooks.** Every element ID and setting key is unchanged. Helpers live in `launcher/settings-ui.js` (tests in `launcher/test/settings-ui.test.js`).
- **Preview.** `node tools/serve.mjs launcher 4330`, open `http://127.0.0.1:4330/?update=idle&dev`, then click Settings. `update=idle` shows the Updates section, `dev` shows Player name and Checker textures.

## Slint launcher: updater and single instance (2026-12-08)

Two modules in `mako-launcher-core` replace the Tauri plugins for the later Slint launcher. The Tauri launcher does not use them yet; it keeps `tauri-plugin-updater` and `tauri-plugin-single-instance`. Plan: [plans/2026-12-08-slint-launcher.md](plans/2026-12-08-slint-launcher.md).

- **`update_feed`.** Reads the same `latest.json` (static `platforms` or the single-platform form; our `files` object stays in `raw_json` for the delta path) from `Settings::endpoints_for(channel)`. It fills `{{target}}`, `{{arch}}`, `{{current_version}}` and `{{bundle_type}}` like the plugin. Platform keys are `<os>-<arch>-<nsis|appimage>`, then `<os>-<arch>`. Only versions newer than the running one count (semver precedence; build metadata is ignored). The manifest and the download URL must use https (plain http only with `Settings::allow_insecure`, which tests use for `127.0.0.1`). The download is held in memory with a 512 MiB limit and progress callbacks. It is checked with `minisign-verify` and the same base64 key and signature format as the plugin. The signature's trusted comment must name the announced version (`requireSignedVersion`, as in `tauri.conf.json`). The file must start with `MZ` (NSIS) or `\x7fELF` (AppImage). Nothing is written to disk before it passes.
- **Install.** `InstallKind::detect()`: NSIS when `uninstall.exe` is beside the running exe, AppImage when `$APPIMAGE` names a file, otherwise `Other` (no self-update). Windows: the installer is written to `%TEMP%\mako-launcher-<version>-updater\` and started with `/P /UPDATE /R /ARGS <launcher arguments>` (the plugin 2.14 arguments for `installMode: passive` with restart), then `/D=<folder of the running launcher>`, so a moved or copied install updates itself and not the folder in the registry; the caller then exits. A start that still finds `update-target` naming a newer version does not install that version again on its own. When Windows app control (Smart App Control) refuses to start the installer (error 4551), the footer says "Windows blocked the update" and `update-target` stays, so the next start does not try again by itself. Linux: the new file is written next to `$APPIMAGE` as `.<name>.<pid>.update`, gets the old file mode, and is renamed over it (one atomic rename).
- **State machine.** `update_feed::run_check(&Arc<Updates>, kind, channel, auto_update, manual)` is the blocking twin of `tauri_update::run_check`: same phases, same retry plan, same delta try first (`delta::prepare`) and full download as the fallback. Run it on a worker thread.
- **`single_instance`.** `single_instance::acquire(callback)` returns `Outcome::First(Primary)` (keep it alive for the whole run) or `Outcome::Second` (exit). The first launcher listens on a local socket named `mako-launcher-<hash of the user name>` (named pipe on Windows, abstract socket on Linux, `mako-launcher-<hash>.sock` in `$XDG_RUNTIME_DIR` or the temp folder on macOS). A second launcher sends `show`, reads the reply and exits; the first one gets `Message::Show` in its callback. A name nobody answers on is taken over (stale socket file on macOS). If listening fails, `acquire` returns an error and the launcher should start anyway. Run the delta helper check before it.
- **Dependencies.** `interprocess` (`0BSD OR Apache-2.0`) with its `0BSD` helpers `doctest-file` and `recvmsg`, so `deny.toml` now allows `0BSD`. `semver` for versions.
- **Tested.** Unit tests in the core crate against a `127.0.0.1` server and temp files. Not tested: a real NSIS install on Windows, a real AppImage self-replace, https against the live feed.

## Slint launcher (in progress): 2026-12-08

The launcher UI moves from the Tauri webview to [Slint](https://slint.dev) (used under GPL-3.0-only). The new binary is `mako-launcher-slint` in `crates/mako-launcher-slint`; the Tauri launcher stays the shipped launcher until the Slint one reaches parity.

- **Shell.** Frameless 1180 x 780 window (minimum 1024 x 640) with the same title bar, brand, top navigation and footer as the web launcher. Pages are empty for now; each page has its own `ui/pages/<page>.slint` and `src/pages/<page>.rs`, so they can be built in parallel. All colours, sizes and fonts are in the `Theme` global in `ui/theme.slint`.
- **Fonts.** Slint does not read `woff2`, so `launcher/assets/fonts/` also holds `Poppins-Regular.ttf`, `Poppins-SemiBold.ttf` and `Tektur-Variable.ttf` from the upstream Google Fonts repository (OFL).
- **Run.** `cargo run -p mako-launcher-slint`.
- **Screenshots.** `mako-launcher-slint --screenshot out.png [--page play|mods|packs|servers|settings] [--state <fixture>] [--size 1180x780] [--tab N]` draws one page headless with the software renderer and saves a PNG. `--tab N` presses Tab N times first, to show the keyboard focus. No window and no display are needed. The workflow `launcher-slint-shots.yml` runs it for every page on pull requests that touch `crates/mako-launcher-slint/**` or `launcher/assets/**` and uploads the PNGs as the artifact `launcher-slint-shots`.

## Slint launcher: packaging (2026-12-14)

Plan row 13. This is the shipped launcher since 0.2.0. The Tauri launcher stays in the repository until plan row 14 and is no longer released.

- **Executable name.** The crate keeps the binary name `mako-launcher-slint`, because the Tauri crate still builds a binary called `mako-launcher` in the same workspace (two packages with one binary name collide in `target/`). `tools/package-launcher-slint.py` installs it as `mako-launcher(.exe)` in the installer, the zip, the AppImage and the delta file list. Row 14 deletes the Tauri crate and then adds `[[bin]] name = "mako-launcher"` to `crates/mako-launcher-slint/Cargo.toml`; the packaging tool only needs its `SLINT_BIN` constant changed. On Linux the window class is the executable name, so `StartupWMClass=mako-launcher` in `install.sh` keeps matching.
- **Version.** Still read from `crates/mako-launcher/tauri.conf.json` (the launcher's `build.rs` and the packaging tool both read it). Bump it there for a release; row 14 moves it into `Cargo.toml`.
- **Windows exe.** Release builds are GUI-subsystem programs (no console window). `build.rs` embeds the Mako icon (`crates/mako-launcher-slint/assets/icon.ico`) and the version info (product and description "Mako Launcher", company "Mako Client", file and product version) with `tauri-winres`, already in the dependency tree. With the GNU toolchain `windres` needs a target folder whose path has no spaces; the build stops with a message otherwise (the Tauri crate's workaround is not ported).
- **Tool.** `python3 tools/package-launcher-slint.py windows|linux [--launcher F --client F --client-v3 F] [--target TRIPLE] [--arch ...] [--out DIR] [--release [--channel stable|experimental] [--release-dir DIR]]`. Without `--launcher`/`--client` it runs `cargo build --release -p mako-client -p mako-launcher-slint`. `python3 tools/test-package-launcher-slint.py` checks file names, the installed file set and the AppDir layout with fake binaries (it compiles the NSIS installer when `makensis` is installed; CI runs it).
- **Windows output** in `.local/launcher-slint/`: `MakoClient-<version>-windows-<x64|arm64>/` and `.zip` (`mako-launcher.exe`, `mako-client.exe`, optional `mako-client-v3.exe`, `THIRD_PARTY_NOTICES.md`; no DLLs, the UI is statically linked and uses the system's OpenGL), and `MakoClient-<version>-windows-<x64|arm64>-setup.exe`. `makensis` is needed (Windows: `choco install nsis`; Fedora: `dnf install mingw32-nsis`), so the installer can also be cross-built on Linux.
- **Installer** (`crates/mako-launcher-slint/packaging/windows/installer.nsi`, own script, because `cargo-packager`'s output could not be checked against the old one without a Windows machine). It matches the Tauri installer: per user, folder `%LOCALAPPDATA%\Mako Launcher` (an existing install's folder from `HKCU\Software\Mako Client\Mako Launcher` wins), uninstall entry `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Mako Launcher` (publisher "Mako Client", version, icon, `uninstall.exe`, quiet uninstall string), Start Menu shortcut "Mako Launcher", desktop shortcut (finish page checkbox; always in `/S` and `/P` runs; on `/UPDATE` only if the player still has it), `uninstall.exe`, the cleanup of the first "Mako Client" install (the old `installer-hooks.nsh` logic), and the uninstaller's "Delete the application data" box (`/DELETEAPPDATA` in silent runs) for `%APPDATA%\eu.makomc.launcher` and `%LOCALAPPDATA%\eu.makomc.launcher`. It also removes `.mako-update` on uninstall.
- **Updater arguments.** The installer accepts what `update_feed::nsis_arguments` (and plugin 2.14) pass: `/P` (progress page only, no questions, closes itself), `/UPDATE` (stops a running `mako-launcher.exe`, waits up to 20 s until the program files can be written, asks to retry if the game still holds one), `/R` (starts the launcher afterwards), `/ARGS <text>` (everything after it goes to the launcher). `/S` and `/D=` are NSIS's own.
- **Delta list.** The installer installs exactly `mako-launcher.exe`, `mako-client.exe` and optionally `mako-client-v3.exe`, the same files as the Tauri installer, and the tool builds the signed `files-windows-<arch>.json` from that same list (`tools/release-files.mjs`, without `--nsis-main`: the Slint exe has no Tauri stamp). `THIRD_PARTY_NOTICES.md` is only in the zip, because a listed file that is missing on an old install makes the delta unusable. A program file over 25 MiB means no delta list, and launchers download the full installer. That is the case since the game grew past it (36.3 MB on 2026-12-30). The installer itself has to stay under 25 MiB (22.7 MB on that day), or the tool stops: the update host takes no larger file, and no installed launcher could update any more.
- **Files of older releases.** The installer deletes `WebView2Loader.dll` (Tauri needed it) and a `mako-client-v3.exe` when the new release has none. The launcher prefers the v3 game when it finds one, so an old one left behind would be started instead of the new game.
- **No DLL besides Windows.** MSVC builds link the C runtime in (`+crt-static`), because `vcruntime140.dll` is missing on a fresh Windows. The tool reads the import table of every program and stops when one needs a DLL that is not part of Windows.
- **Release folder** (`--release`, on the founder's PC): `.local/release-slint/<channel>/<version>/` with the setup, the zip, `.sig` made by `cargo tauri signer sign --app-version <version>` (the signature names the version, as `requireSignedVersion` needs), `SHA256SUMS-windows`, the delta files if there are any, and `latest.json` from `tools/release-manifest.py` (keys `windows-<arch>` and `windows-<arch>-nsis`). The default channel is `experimental`. The endpoint and the key pair in `~/.mako` are found as in `package-launcher-windows.ps1`; environment variables win.
- **Checks before anything can be published.** A launcher that was built without its feed could never be updated again, so the tool stops before the build when the endpoint or the public key is missing, not https or has an unknown field, and after the build when the launcher does not hold them, when the signature was made with another key, or when it does not name the version.
- **Publishing.** `tools\publish-updates.ps1 -Channel experimental`, later `-Channel stable`. Stable takes the files of Experimental and only changes the addresses in `latest.json`, so everybody gets the build that was tried. The zip goes only to the GitHub release, because it is too large for the update host. The script stops when a live channel cannot be read (a deploy replaces the whole site, so that channel would be gone) and when the release has another key than the live one. `tools/test-publish-updates.py` runs the script against a local server.
- **Linux.** `package-launcher-slint.py linux` builds `MakoClient-<version>-linux-<x86_64|aarch64>.AppImage` (the same name as now, so it replaces the file at `$APPIMAGE`; `install.sh` finds `.DirIcon` in it). The AppDir has `usr/bin/mako-launcher`, `usr/bin/mako-client` (and `-v3`), an `AppRun` that starts the launcher, the desktop file and icon. No libraries are bundled: the launcher takes xkbcommon, fontconfig, wayland, X11 and OpenGL from the system (the tool prints the list from `ldd` and stops on missing ones), and `AppRun` sets nothing. It only removes paths into another AppImage: after the update the old launcher starts the new file with its own `LD_LIBRARY_PATH` and GTK variables. `appimage_env.rs` still removes `APPDIR` and `APPIMAGE` before the client starts.
- **Workflow.** `.github/workflows/release-slint.yml` runs for every published release, pre-releases too, and by hand. The `appimage` job (x86_64 on `ubuntu-22.04`, aarch64 on `ubuntu-22.04-arm`, environment `linux-release`) builds and signs the AppImage with `MAKO_LINUX_UPDATE_KEY`, writes `latest-linux-<arch>.json` and attaches both to the release (by hand: give the tag as input and run it with `--ref <tag>`). appimagetool 1.9.1 is downloaded and checked against a pinned SHA-256. The `windows` job builds the unsigned x64 and ARM64 installers and zips and attaches only the ARM64 ones. The x64 files stay workflow artifacts: they have the names of the signed ones, but cannot update themselves. The signed Windows x64 installer and delta list come from the founder's PC with `--release`. The x86-64-v3 and PGO client options of the Tauri release are not wired into this workflow yet (`--client-v3` exists in the tool).
- **Release checklist.** The steps on real hardware are in [slint-release-checklist.md](slint-release-checklist.md).
- **Handover test.** `handover-test.yml` (by hand) builds the launcher of tag v0.1.35 and two Slint releases with a key made for the run, installs the old one on a Windows and a Linux runner and lets both updates happen by themselves (`tools/test-handover.py`). It checks the installed files, that leftovers are gone, the entry in "Installed apps", the shortcuts, the kept settings and channel, and on Linux that nothing of the new launcher comes from the old AppImage. Run it before a release that changes the packaging or the updater.
- **Not tested by it.** A signed-in account that comes over (the runner has none), SmartScreen, a game that is running during the update, the cleanup of the first "Mako Client" install, and real graphics drivers. These are in the release checklist.

## Slint launcher: match game theme and interface sounds (2026-12-15)

Settings → Appearance got two more controls. No new crate: the sounds reuse `mako-audio` (cpal for output, lewton for Ogg Vorbis, already in the client), which gained a small WAV decoder and a `Player` for short interface sounds.

- **Match game theme** (`match_game_theme`, default off). The launcher colours follow what the game saves in its mod settings. `mako_mods::GameTheme::read(config_dir)` reads the newest `mods/*.json` in the game's config folder (`servers::game_config_dir()`, the player who played last) and returns the menu preset (Default, Sakura, Autumn, Winter) and the accent colour; applying a `.makotheme` in the game leaves exactly these in the file, not its launcher section. `GameTheme::launcher()` maps the preset to a launcher palette (Default keeps the standard look; Sakura, Autumn and Winter are light, in pink, orange and ice blue) and a custom accent replaces the preset's accent. With Default or a built-in theme chosen, the launcher shows the built-in theme of the game's menu theme, with its picture (Default shows Mako). With a theme of the player's own chosen, the colours are laid over it and its pictures and sounds stay. It is read again when the launcher window comes back after the game exits, so changes made in game show up. With no readable game settings the launcher keeps the chosen look.
- **Interface sounds.** `launcher.sounds.click`, `hover` and `launch` of the active theme (Ogg Vorbis or RIFF WAV with 8, 16, 24 or 32 bit integer or 32 bit float samples, mono or stereo) play on button clicks, on hovering a button (at most once per 80 ms) and when the game starts. The audio device opens on a background thread only while the shown theme has sounds, the volume is above 0 and Light launcher is off; it closes when the theme without sounds is chosen, Light launcher is turned on or the volume is 0. A missing or broken device logs one warning and the launcher stays silent. Hover and click are wired into the shared button components (Button, Btn, dialog buttons, nav tabs, Settings rows and segments); the Play page's own buttons have no click sound yet, only the launch sound.
- **Sound volume** (`sound_volume`, 0 to 100, default 60): a slider in Settings → Appearance that saves when released. It scales every interface sound.

## Slint launcher: built-in themes (2027-01-01)

The picker lists Default, then Mako, Sakura, Autumn and Winter, then the installed themes. The four are the `.makotheme` files of [brand/pixel-themes](../brand/pixel-themes/README.md), built into the launcher (about 110 KB). A chosen built-in theme is written to the `themes` folder, so the game shows it like any other launcher theme. Their names are reserved: an import with the same name gets its own file, and the Theme Studio does not open them. Code: `src/builtin_themes.rs` and `appearance::compose`.

## Slint launcher: keyboard (2026-12-15)

Every button, link, tab, row and switch of the Slint launcher is a `Pressable` (`ui/pressable.slint`): a `TouchArea` inside a `FocusScope`, so Tab and Shift+Tab move through them in the order they are drawn, Enter or Space presses the focused one, and a 2px ring in `accent-bright` shows it (only after Tab, like `:focus-visible` in the web launcher; a mouse click does not take the focus). Disabled buttons are skipped. Escape closes the account menu, sign-in, crash, import, Quick setup, version and server dialogs also while one of their buttons has the focus, because each dialog's key handler now wraps the dialog. The window buttons (minimize, maximize, close) stay mouse-only, like a native title bar.

## Slint launcher: make a theme (2026-12-15)

Settings → Appearance → **Make a theme** builds a theme without a text editor: a background picture (a PNG, JPEG or WebP file up to 8 MB, chosen with Browse or typed as a path), an accent colour (eight swatches or a typed `#rrggbb`) and a button style (Square, Rounded, Round, which is the theme's `launcher.corner_radius` of 2, 10 or 22; buttons are drawn at 0.8 of it through `Theme.button-radius`). Every change shows on the window at once: the draft is turned into the real file bytes, read back with `ThemeBundle::from_bytes` and put on screen like an installed theme. Discard shows the chosen theme again.

Save writes an ordinary `.makotheme` (no new format): `theme.json` with `name`, `accent` (so the game's menus use the colour too) and a `launcher` section (`palette.accent`, `corner_radius`, `background` of kind `image` with `fit: cover`), plus `assets/background.<ext>`. The file goes to the launcher's `themes` folder (`<slug>.makotheme`; the same name replaces the earlier file) and to the game's themes folder (`mods/themes` in the game config folder, which the game's theme list reads), and becomes the launcher's theme. Code: `src/pages/settings/editor.rs`; screenshot state `--page settings --state theme-editor`.

## Slint launcher: client log dialog (2026-12-16)

Client Log on the Play page opens the log inside the launcher, like the web launcher's dialog: the latest 16 KB of `logs/client.log` (`client_log::tail`, which starts the view on a whole line), read again every second while the dialog is open and kept scrolled to the bottom unless the player scrolled up. One worker thread does the reading (`src/pages/log.rs`): it compares the file's size and change time first and only reads when they changed, and it ends when the dialog closes, so nothing runs while it is shut. Under the log: Open folder (the `logs` folder in the file manager), Copy log (the shown text to the clipboard) and Refresh log. Screenshot state `--page play --state log`.

## Slint launcher: arrow keys and dialog focus (2026-12-16)

- **Arrow keys.** In the Settings menu, Up and Down open the next or previous section and move the focus with it; in a segmented control (Hide / Keep open and the like), the arrows pick the next or previous option. Both go round at the ends. On a closed drop-down (Mods and Packs filters, the long Settings choices), Up or Down opens the list; in the list, Up, Down, Home and End move, Enter or Space picks, Escape or Tab closes it, and the focus goes back to the box. Same as the web launcher's `popover`.
- **Focus trap.** Every dialog sits in a `FocusTrap` (`ui/pressable.slint`): it takes the focus when the dialog opens, calls the dialog's `escape`, and has an invisible stop before and after the dialog. When Tab reaches the stop after the last control, the focus goes to the first one, and Shift+Tab from the first goes to the last (the Rust side sends the Tab, `src/focus.rs`). The consent question has the trap too but no Escape.
- **Focus back to the opener.** Each `Pressable` gets a number; pressing one with Enter or Space notes it. When the window's first dialog opens it keeps that number, and when the last dialog closes that button takes the focus again with its ring, like a web `<dialog>`. A dialog opened with the mouse leaves the focus where it was.
- **Screenshots.** `--keys tab,shift-tab,up,down,left,right,return,space,escape` presses keys (after `--tab N`), for example `--page settings --tab 6 --keys down,down`.

## Slint launcher: release notes (2026-12-16)

The changelog dialog and the Play page's What's new no longer use a hand-written list. They show the notes of the launcher's own GitHub release (`v<version>`): `release_notes::parse` keeps the `#` headings and `-` entries of the release body, drops bold and code marks and link targets, and the trailing pull request numbers. What's new is one card: the version and how long ago it came out (`published_at`), then three short highlights side by side, each with a kind tag (New, Fix, Faster, Preview). `release_notes::highlights` picks them: a `### Highlights` section wins; otherwise the sections take turns and the Dev build preview comes last. The kind comes from the section heading (Fixes, Performance, New, preview) or, for a topic heading such as Game, from the entry's words. A title is the topic before a colon ("Riding") with the first clause after it as the short line. Without a colon it is a short first clause, or else the entry's subject, cut to four words ("Item icons"), with the rest as the short line. Short lines are cut at a word with an ellipsis; the full text stays in the changelog. The changelog shows all entries under their headings (kind tags for kind headings, topics before a colon in bold) and scrolls when long, with an All releases link. The notes are fetched once per version and kept in `release-notes.json` in the launcher config folder (`docs/data-we-send.md` row 18d). Without notes (offline on a version's first start, or an empty release) the Play page shows one quiet line with an All releases link. Screenshot states: `--page play --state changelog` (notes of 0.1.31), `--state no-notes`, and `--state light` / `changelog-light` (a light theme with a purple accent), and `--state glass` (the peaks picture theme with see-through cards).


## Slint launcher: import shows only found clients (2026-12-16)

The import dialog and Settings → Import list only clients that `mako_import::detect` found on this computer (Lunar: `~/.lunarclient`, also `%USERPROFILE%\.lunarclient` on Windows; Dawn: `.dawn/profiles` in the home folder, `%APPDATA%` on Windows, with the settings of Auto Sync profiles in `.dawn/auto-sync/groups`; Badlion: `.badlion` or `Badlion Client` next to them, or `bac` in `.minecraft`; LabyMod: `LabyMod` or `labymod-neo` in `.minecraft`; the Minecraft Launcher: `.minecraft/options.txt`). The first-run dialog opens only when one of them has something to import. Each row has one button; the dialog's own Not now closes it. A row without the client's icon (read from the installed launcher on this computer) gets a neutral tile with the first letter instead of a generic cube. Settings → Import says "Looking for other clients…", "No other clients found.", "No saved settings found in <client>." or "Nothing new to import." in one line when there is no row. Screenshot states: `--page settings --state import` and `--state import-none`.

## Slint launcher: theme cards (2026-12-16)

Settings → Appearance shows the themes as a grid of cards instead of a row of buttons, so any number of themes fits: as many cards side by side as fit at least 10 rem wide each, more rows below. Each card has a small drawing of the launcher in the theme's colours (window, side bar and the accent Play button) with the theme's background picture behind it when it has one, then the name and "by <author>" ("Built in" for Default). The chosen card has an accent border and a check mark. Click or Enter picks a card; the arrow keys pick the next or previous one. The picture is decoded once when the theme list is read, on the worker thread, at most 384x216 (`theme_art::thumbnail`). Screenshot state `--page settings --state appearance`.

## Slint launcher: display scaling (2026-12-16)

`--scale 1.25` (0.5 to 4) draws a screenshot as on a desktop set to that scale: `--size` stays in logical pixels and the picture is the size times the scale. Every page and the dialogs were checked at 1.25x, 1.5x and 2x at 1024x640 and 1920x1080: the layout is the same as at 1x (Slint lays out in logical pixels), text, icons and the logo are drawn at the full resolution, so nothing is blurry. One overlap was found and fixed: at 1024 px the BETA badge and the account chip covered "Settings" in the top bar. The tabs stay centred but move left when the badge and the chip would reach them.

## Slint launcher: background picture and readable text (2026-12-16)

A theme's background picture now takes the place of the reef scene in the Play hero; around the hero the Play page keeps its solid window colour. On every other page the picture fills the window behind the page, and the text over it picks its own colour. `contrast.rs` shrinks the picture (with the theme's `dim`, if it sets one) to a grid of at most 48 cells of WCAG luminance when the theme loads, off the UI thread. When the theme is shown or the window size changes, six text areas (top bar, page header, Settings menu column, main column, footer, and the whole body for pages without a menu) look at the cells under them. Each takes light or dark text (`ThemeArt.bar`, `.header`, `.side`, `.main`, `.footer`, `.body`), whichever has more contrast for its dimmest text, ignoring the brightest or darkest 5% of cells. If even that is under 4.5:1, a black or white scrim of just the needed strength goes behind the area (blended in sRGB like the renderer). When all areas below the bar want the same ink, they share the strongest scrim, so there are no seams. Nothing runs per frame. List rows (Mods, Packs) sit on a panel over the picture. A theme that does not set `dim` is no longer darkened by 35%: a bright picture stays bright and gets dark text. Screenshots: `--background <picture>` shows a picture as a theme on any page.

## Slint launcher: Theme Studio (2026-12-16)

Since 2027-01-01 (0.2.1) the Studio is in every build; from 2026-12-23 until then it was only in Dev builds.

Settings → Appearance → **Open Theme Studio** starts the Studio as its own window, a second process (`mako-launcher --theme-studio [--theme <file>]`, `src/studio_window.rs`); when that cannot start, it opens as a full page over the Settings page. **Edit in Theme Studio** opens the chosen theme. In the game, **Edit theme** (Themes page) starts the same window: a launcher with the Studio names its program in `MAKO_THEME_STUDIO_EXE`, and a game started without one looks for `mako-launcher-slint` beside itself. The macOS release is still the old Tauri launcher, which has no Studio. The Studio window reads the saved preferences again before it saves the theme choice, so a setting changed in the launcher meanwhile is kept.

Left column: a card per picture slot, then accent colour, text over the picture, button style and name. Right: a live preview of the launcher (Play or Other pages) drawn from the same `ThemeArt` properties the real pages use. Save and Discard (back to the chosen theme) sit in the header; the full-page form also has Close (the draft is kept for the next open). Closing the separate window ends its process, so it asks first when there is unsaved work.

Picture slots, all from the existing `.makotheme` format: **Background** (`launcher.background` of kind `image`, PNG, JPEG or WebP), **Figure** (`launcher.art`, PNG or WebP, left or right side, scale 1, opacity 1), **Logo** (`launcher.logo`, PNG). Each takes a file from Browse… (system file window) or a typed path, and is checked for its extension, the 8 MB asset limit and that the content really is that format. The simple path stays one step: pick a background and save, the rest keeps its defaults.

Text over the picture: Auto (the contrast picker above), Light, Dark or a custom `#rrggbb`. This is the new optional `launcher.palette.picture_text` field; older launchers ignore it. A set colour is kept as is, and the scrim still goes behind it where it would fall under 4.5:1.

Pictures are cleaned before they go into a theme (see "theme pictures without metadata" below). Code: `ui/studio.slint`, `src/pages/settings/editor.rs`; screenshot states `--page settings --state studio`, `studio-simple`, `studio-other`, `studio-frame`.

Framing (#392): a new background that fills the window opens a framing step. A box with the launcher window's default shape (1180:780) sits over the picture; drag moves the picture, the wheel or − / + zoom (1 to 4 times). "Use this frame" crops the picture to the box (`editor::crop_rect`, `picture_clean::crop`, same format); "Whole picture" keeps it uncropped. The picture as it came in stays in the draft, so **Frame…** on the background card frames it again from the full picture. The card's "Shows" choice sets `launcher.fit`: Filling the window (`cover`) or Whole (`contain`). The crop is baked into the picture, so the file format, older launchers and the game need nothing new.

## Slint launcher: light and dark variants (2026-12-17)

One theme can hold a light and a dark variant. In the file it is an optional `launcher.variants` block: `mode` (`system`, `light` or `dark`) and `light` / `dark` objects that may hold `palette`, `gradient`, `background`, `fit`, `dim` and the colours of `components` (no radii, no part pictures). Whatever a variant does not name comes from the base `launcher` section, so old files load unchanged, older launchers and games ignore the block and show the base, and `theme_version` stays 1. A variant can replace a field but not clear one: if the dark look has a picture and the light one should have none, the light variant needs a colour or a picture of its own.

`mako_mods::LauncherTheme::resolved(dark)` lays a variant over the base; `for_scheme(system_dark)` picks the variant by `mode`. The launcher resolves the theme before it builds its look (`theme_art::scheme_of`) and follows the operating system live: winit's `ThemeChanged` event plus one read shortly after the window is shown (`appearance::follow_system_scheme`); `MAKO_LAUNCHER_SCHEME=light|dark` forces it. The game keeps `App::system_dark` from the same winit event and passes it to `launcher_look` (`MAKO_SNAPSHOT_LIGHT=1` for the snapshot tool).

In the Studio, **Light / Dark** at the top of the editor switches what is edited (One look, Light, Dark) and **Use** picks the mode. The draft holds the variant being edited in its normal fields and the other one in `Draft::pair`; the preview shows the variant being edited. When written, the dark variant is the base (what older launchers show) and the light one is the difference to it. A light variant with its own picture saves it as `background-light.<ext>`. New colour row **Window** (`palette.bg`). Screenshot states: `--page settings --state studio-window-light` and `studio-window-dark`.

## Slint launcher: readability check in the Theme Studio (2026-12-17)

While a draft is edited, `src/theme_check.rs` checks text against what is behind it with WCAG's contrast ratio: below 4.5:1 for body text, below 3:1 for large text (the page title over the picture). It checks the main and dim text on the window colour (both ends of a gradient) and on cards, the nav text on the top bar and the side menu when they have a colour of their own (the launcher picks the better of its light and dark ink there), the button text on the normal, hover and pressed colours (as `ThemeParts` works them out; a label is short and semibold, so it is held to 3:1 like large text: the launcher's own blue with white text is 4.3:1), and, when the theme sets its own text colour over the picture, that colour against the lightest and darkest cells of the picture under each text area (`contrast.rs` grid). Auto text is never flagged: the launcher picks light or dark and shades the picture itself.

It is pure arithmetic and runs on the worker thread that builds the preview (`theme_art::from_bundle`), once per shown draft, never per frame. The Studio's toolbar shows a chip ("2 hard to read"); it opens a list with a **Fix** for each problem. Fix moves that colour lighter or darker in HSL, keeping hue and saturation, to the nearest colour that passes on every background it sits on; when no colour can (the picture has both bright and dark areas), the button says **Auto** and gives the choice back to the launcher. In edit mode the parts with a problem get a red outline in the preview (`StudioIssues` in `ui/pick.slint`). Screenshot state: `--page settings --state studio-window-contrast`.

## Slint launcher: theme pictures without metadata (2026-12-16)

No picture in a `.makotheme` carries metadata, so a phone photo's GPS position never ends up in a shared theme.

- `mako_mods::picture_meta::strip_metadata` walks the container without decoding anything and copies the image data byte for byte. JPEG keeps JFIF (APP0), the ICC profile (APP2 `ICC_PROFILE`), Adobe (APP14) and the image segments; it drops EXIF and XMP (APP1), IPTC (APP13), every other APPn, comments, and anything after the end marker (a phone's extra depth or HDR pictures). PNG drops `eXIf`, `tEXt`, `iTXt`, `zTXt` and anything after `IEND`. WebP drops the `EXIF` and `XMP ` chunks and clears their flags in `VP8X`. It also returns the EXIF orientation it found.
- The theme writer (`Theme::to_file_bytes_with_assets`) strips every image, logo and art asset, so every theme file the code writes is clean. A picture asset that is not a working PNG, JPEG or WebP is refused (`ThemeError::BadPicture`).
- The launcher (`src/picture_clean.rs`) also turns and shrinks. A picture whose EXIF orientation is not upright is decoded, turned and saved again in its own format, so it does not come out sideways once the tag is gone. A picture over 2560x1440 is also shrunk to fit and saved again (a tall one fits 1440x2560). JPEG is saved at quality 90; PNG and WebP are saved losslessly. The ICC profile is kept. Everything else keeps its bytes. The Theme Studio opens files up to 40 MB; the result must fit the 8 MB asset limit.
- Importing a theme from someone else (a path to a `.makotheme`) cleans each picture the same way and writes the file again before it is installed. Themes that were already in the themes folder before this change keep their pictures until they are saved or imported again. The game's theme list only reads the accent and menu look, not the pictures.

Not done: pictures are stored byte for byte. The code has no helper to strip EXIF data or downscale large pictures, so a phone photo keeps its EXIF block (including any location) and its full size, up to the 8 MB limit. Code: `ui/studio.slint`, `src/pages/settings/editor.rs`; screenshot states `--page settings --state studio`, `studio-simple`, `studio-other`.

## Slint launcher: picture look without a wash (2026-12-16)

After the founder's try with a bright landscape: the picture now shows as it is. There is no scrim over whole areas any more.

- Top bar: over a picture it is dark glass (black at `contrast::BAR_GLASS` = 0.4, the same value as `ThemeArt.bar-glass`), darker only where the picture is too bright for light text, which the bar always uses. The BETA badge and the CLIENT word keep the accent when it reaches 4.5:1 on the bar (`ThemeArt.badge-reads`, worked out with the bar), otherwise they take the bar's text colour.
- Page text: the areas still pick light or dark text from the picture. Where that is under 4.5:1, only the text gets a small rounded shade (`Shade` in `ui/theme.slint`, at most 60%): the Settings title, the Settings menu, section titles, the Mods and Packs counts, the filter labels, the Packs title, page number and note, and the footer texts. Cards and list rows stay solid. The header area is the left 40rem under the bar (the title), and the menu area is the menu's own height, so a bright sun at the right or a dark foreground below does not count. The even-out step between areas is gone.
- "Light launcher" is the low-power switch (no animated scene, particles or video). It does not change colours, so the picture looks the same with it on or off.
- Settings → Game → Start in: saved servers with the same name show their address too ("Minecraft Server (play.example.org)"), and a choice of more than three options, or one wider than 24rem, is a drop-down list (18rem wide) instead of side-by-side buttons. Screenshot state `--page settings --state game-same-names`. Screenshots now show the BETA badge like the real top bar.

## New look of the Play page and a start animation: 2026-12-30

- **Play button** (`ui/play_button.slint`): one frame of dark glass holds the button and the version. The shark swims ahead under the pointer, light follows the pointer and the label grows with the window. While files download, the button fills up.
- **Account** (`AccountChip` and `AccountMenu` in `ui/accounts.slint`): as long as no account is known, the entry in the top bar is a "Sign in" button with our logo. A known account always shows its head and name, also when its sign-in is gone; the menu then says "Sign in again" under the name, and a click on it signs in. After a failed try it says "Try again". Play does the same first: it checks the saved sign-in again and opens the browser only when that sign-in is no longer good. Without a connection it shows the error instead. Every account in the menu has its head, or our logo until its skin is known. Screenshot states `signed-out-known` and `no-head`.
- **What's new** (`ui/whats_new.slint`): kind, title and text stand in one line, with "Full changelog" beside them.
- **Changelog** (`ChangelogDialog` in `ui/changelog.slint`): all releases on the left, the notes of the chosen one on the right. Both come from `api.makoclient.com/v1/releases` and are kept in `releases.json`, so the launcher asks GitHub for nothing any more. A build that is not released shows the newest release.
- **Settings > Discord** (`DiscordCard` in `ui/pages/discord.slint`): one row with the logo, one sentence and one button. A linked account shows its picture and name. Without a Minecraft sign-in the button signs in. Screenshot state `--page settings --state discord-sign-in`.
- **Download card** (`DownloadCard` in `ui/pages/play.slint`): title, a bar with the shark at its front, the size and speed at the left and the time left at the right. A failure shows its reason and "Retry".
- **Start animation** (`ui/intro.slint`): a drop of water appears where the Play button will be, the shark swims into it and splashes, the drop becomes the button and the launcher opens out of it. It takes 1.8 seconds, plays once per start, and a click skips it. It does not play with "Light launcher" on or when Windows' "Animation effects" are off. Every value is computed from one clock (`Intro.at`), so `--page play --state intro-600 --screenshot out.png` shows any moment. The window is see-through until it is open. macOS keeps its solid window, because there the system draws the title bar.

## Versions from our server: 2026-12-30

- **Open or closed.** `GET /v1/versions` on our server lists every version family (1.8, 1.21, 26) with a switch and the name of its picture. A player can choose a version when the launcher can play it (`versions.rs`) and the server has it open. So a version can be in a release first and open for everybody later, without a new launcher. The same switch closes a version again if something is wrong with it: the card shows "Coming soon", Play refuses it with a sentence, and the game's title screen leaves it out (`--closed-version <id>`). A running game goes on.
- **No answer.** Every version except 1.8.9 stays closed until the server has said that it is open: no answer, an answer that makes no sense, or one that does not name the version all count as closed. The last good answer stays in the cache folder (`versions/versions.json`), so a server that is down later closes nothing it had opened. 1.8.9 never waits for the server; only a clear "closed" closes it. A Dev build ignores the switch.
- **Pictures.** They are never in this repository. The launcher loads each one once, checks it against the SHA-256 in its name, and keeps it in the cache folder until the server shows another one. Until then, and when a picture cannot be read, the card shows our own pixel art.
- **When it asks.** At the start and when the version picker opens, at most every five minutes. A request that brought no list is tried again after 15 seconds.
- **Names.** A family with one playable version is called like that version ("Mako 1.21.11"), otherwise "Mako 1.21.x" with the number of versions.
- **Try it.** New launcher: `--screenshot out.png --page play --state picker-closed`, or `picker-kept` for the versions and pictures this computer has from the server. Old launcher in the browser: `?closed`.

## Java for the block list: 2026-12-30

The first start of 1.21.11 builds a list of blocks and items with Mojang's own generator, a Java program inside the server file. The game itself never uses Java. A player without Java 21 had to install one by hand. Now the launcher takes Java from Mojang's public list (`launchermeta.mojang.com`, the one the Minecraft launcher reads), about 85 MB, checks every file against its SHA-1, uses it once in the work folder and deletes it. A Java that is already there is used first. Systems Mojang has no Java for, for example Linux on ARM, still get the hint to install one. `cargo test -p mako-launcher-core -- --ignored installs_from_mojang` runs the whole installation.

## Slint launcher: small screens, front, messages: 2026-12-31

- **Fits the screen.** The window asks for 1180x780. On a screen with less room it takes what is free without the taskbar, and it always stands completely inside, in the middle. Its smallest size (1024x640) shrinks with the screen too (`src/placement.rs`, `room-width` and `room-height` in `ui/app.slint`; the Theme Studio's own window does the same). Windows and macOS say how much is free. X11 only says how large the monitor is, so 48 logical pixels are kept for a panel, the height of the Windows 11 taskbar. On Wayland the desktop limits the window itself.
- **Smallest screen.** Every page works down to 1024x528 logical pixels, a 1280x720 screen at 125 % with a taskbar. What is higher than the window scrolls, now also Play and the Settings menu. On a narrower screen the window gets as narrow as the screen; the pages stay usable, but around 910 pixels (1366x768 at 150 %) the tabs touch our name in the top bar.
- **To the front.** The window comes to the front after a sign-in in the browser, after a second start and after an update (`src/front.rs`). Windows only lets a program do that which the player used last, so the second start hands this right to the first one before it leaves. Where Windows still refuses, the button in the taskbar blinks. While a game starts or runs, a finished sign-in leaves the focus where it is.
- **Messages.** Notices and errors stand under the top bar and short messages float below it, on every page, drawn in one place (`ui/messages.slint`, `src/messages.rs`). The newest message stays its full time.
- **Keyboard.** A long page scrolls until the ring around the focus is in view, and a long drop-down list follows the arrow keys.
- **Sign-in code.** "Copy code" beside the code puts it into the clipboard.
- **Retry** after a failed download starts what was asked for, also a server.
- **Screenshots.** `--light` draws the light launcher theme, and `--game crashed` or another state of Play shows its notice on any page.

## Import without the official launcher, packs and pictures: 2026-12-31

- **Sources.** Lunar, Dawn, Feather, Badlion, LabyMod and a plain `.minecraft`. Dawn takes the profile that has settings (1.8.9 first, then the newest). Lunar falls back to its newer profiles when 1.8 has no `options.txt`. Feather is `%APPDATA%\.feather` (its `mcPath`) or a `feather` folder in `.minecraft`, read like Dawn. Badlion and LabyMod give game options, servers and packs only.
- **Resource packs.** `.zip` files are copied into the folder each version reads. A pack from a 1.8 profile goes to 1.8.9, one from a newer profile to 1.21.11, one from a plain game folder to both. Existing files are kept. Undo removes the copies.
- **Packs page.** It lists packs for the version chosen on the Play page. The old web launcher stays on 1.8.9.
- **1.8.9 picture.** See `version_offers.rs`: the game's own panorama until the server has a picture.
- `import_detect` can also return `feather`.
