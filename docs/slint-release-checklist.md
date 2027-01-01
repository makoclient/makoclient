# Slint launcher release checklist (0.2.0 and 0.2.1)

The steps to run on real hardware when the Slint launcher replaces the Tauri one. They need the signing keys, a real Windows PC, a real Linux desktop and an installed 0.1.x launcher. Background: [launcher.md](launcher.md) ("Slint launcher: packaging", "Delta updates") and [the plan](plans/2026-12-08-slint-launcher.md) ("Handover from 0.1.x").

Mako is in beta and the release itself is the test ([decisions.md](decisions.md), 2026-12-30). So only the steps marked **must** come before Stable: they decide whether installed launchers can still be reached afterwards. Everything else can follow with the players.

Tick each box. If a **must** step fails, stop and write down what you saw. Do not publish to Stable.

## 0. Before you start

- [ ] `main` is green and includes every Slint PR you want in 0.2.0.
- [ ] The website (`tools/site-worker`, `web/install.sh`) is deployed from this `main`. The older one offers files of a pre-release for download.
- [ ] Version: `"version"` in `crates/mako-launcher/tauri.conf.json` is `0.2.0`. The Slint build reads its version from there, and the release workflow refuses a tag that does not match it.
- [ ] One Windows 10 or 11 PC with **0.1.x installed through the normal installer** (not the zip, not a dev build). Write down the exact version under Settings → About.
- [ ] One Linux desktop (any distro with FUSE) with **0.1.x installed by `install.sh`**, so the launcher is `~/.local/share/mako-client/MakoClient.AppImage`.
- [ ] Sign in on both and play once, so there are a saved account, preferences, a theme and a `client.log` to carry over.
- [ ] Back up the settings folders, so you can repeat the test: `%APPDATA%\eu.makomc.launcher`, `%LOCALAPPDATA%\eu.makomc.launcher` and the game's `%APPDATA%\mako-client` on Windows; `~/.config/eu.makomc.launcher`, `~/.local/share/eu.makomc.launcher` and `~/.config/mako-client` on Linux.

## 1. Build and sign 0.2.0

### Windows (founder's PC, Windows key)

- [ ] Nothing to set on the founder's PC: the tool takes the key pair from `~/.mako` and the endpoint `https://updates.makoclient.com/{channel}/latest.json?...` by itself. `MAKO_UPDATE_ENDPOINT`, `MAKO_UPDATE_PUBKEY` and `TAURI_SIGNING_PRIVATE_KEY` (text or file) win when they are set. `{channel}` has single braces, unlike `{{target}}`, `{{arch}}` and `{{current_version}}`. The tool stops when a setting is missing, when the finished launcher does not hold it, or when the signature has another key or no version.
- [ ] If the key has a password, put it in `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` in that shell only.
- [ ] **Must.** Run `python tools/package-launcher-slint.py windows --release --channel experimental`. Build once: Stable later gets the same files.
- [ ] Look at the output in `.local/release-slint/experimental/0.2.0/`. It must hold `MakoClient-0.2.0-windows-x64-setup.exe` and its `.sig`, the zip, `SHA256SUMS-windows` and `latest.json`.
- [ ] **25 MiB limit of the update host.** The setup must be smaller (26,214,400 bytes; the tool stops otherwise): measured 22,680,809 bytes on 2026-12-30. `mako-client.exe` is larger (36.3 MB), so there is no delta list (`files-*.json`) and every launcher downloads the setup. That is not new: 0.1.35 had none either.
- [ ] Open `latest.json`. `version` is `0.2.0`. Both `windows-x86_64` and `windows-x86_64-nsis` exist. Every URL is https.
- [ ] Right-click the setup → Properties → Details: product "Mako Launcher", version 0.2.0, Mako icon.

### Linux (CI, Linux key)

- [ ] Push the tag `v0.2.0` and create the GitHub release as a **pre-release**, so it does not become the Linux feed yet. This starts `release-slint.yml` by itself (by hand: `--ref v0.2.0`, because the `linux-release` environment refuses branches).
- [ ] The old workflows `release-linux.yml` and `release-windows-arm.yml` do not start. They build the Tauri launcher under the same file names.
- [ ] The release gets `MakoClient-0.2.0-linux-x86_64.AppImage`, `.sig`, checksums, `latest-linux-x86_64.json`, and the aarch64 files.
- [ ] Open `latest-linux-x86_64.json`: version 0.2.0, the URL points at this release, the signature is not empty.

## 2. Windows: 0.1.x → 0.2.0 by delta update

Does not apply to 0.2.0: `mako-client.exe` is over the limit in step 1, so there is no list. If a later release has one again, the update must work the same way with a download the size of the changed files, `.mako-update\journal.json` and `backup\` must be gone after the window showed, and a new launcher that is killed before its window appears must be rolled back on the next start.

## 3. Windows: 0.1.x → 0.2.0 by full installer

- [ ] Publish 0.2.0 to **Experimental** with `tools\publish-updates.ps1 -Channel experimental` (all files first, `latest.json` last; the script does this).
- [ ] **Must.** On the test PC, in the 0.1.x launcher, switch Settings → Updates → channel to Experimental and press Check for updates. Watch the footer pill: "Update 0.2.0 available" → "Downloading 0.2.0… NN%" → "Update 0.2.0 ready".
- [ ] **Must.** Press Restart to update. A small NSIS progress window shows (no questions, no Next buttons), closes itself, and the new launcher opens. Settings → About says 0.2.0.
- [ ] **Must.** The data came over: same account signed in, same preferences (channel, theme, Launcher while playing), the import dialog does not come back if it was dismissed before.
- [ ] **Must.** Press Check for updates in 0.2.0. It must answer that this is the newest version, not that it cannot check.
- [ ] Close it and start it again from the Start menu shortcut, then from the desktop shortcut. Both open 0.2.0. `WebView2Loader.dll` is gone from `%LOCALAPPDATA%\Mako Launcher\`.
- [ ] If the game was running: the installer asks to retry while the game holds a file. Close the game, press Retry, and it finishes.
- [ ] "Installed apps" now shows **Mako Launcher 0.2.0**, publisher "Mako Client", the Mako icon.

## 4. Windows: NSIS install, shortcuts and uninstall

Fresh install:

- [ ] On a user account that never had Mako (or after uninstalling with data), run `MakoClient-0.2.0-windows-x64-setup.exe`. No admin prompt (per-user install).
- [ ] It installs to `%LOCALAPPDATA%\Mako Launcher\` with `mako-launcher.exe`, `mako-client.exe` (and `mako-client-v3.exe` if built) and `uninstall.exe`. No other files.
- [ ] Start menu: "Mako Launcher". Desktop shortcut only when the finish-page box was ticked. Both have the Mako icon and open the launcher.
- [ ] No console window appears when the launcher or the game starts.
- [ ] SmartScreen: note what it shows (the exe is not code-signed with a certificate; this is the same as 0.1.x).

Silent and updater switches (from a command prompt in the download folder):

- [ ] `MakoClient-0.2.0-windows-x64-setup.exe /S` installs with no window and makes the desktop shortcut.
- [ ] With the launcher running, `... /P /UPDATE /R /ARGS --test` closes the running launcher, shows only the progress window, and starts the launcher again afterwards.

Uninstall:

- [ ] Settings → Apps → Mako Launcher → Uninstall, **without** "Delete the application data". The install folder, both shortcuts and the Apps entry are gone. `%APPDATA%\eu.makomc.launcher` stays.
- [ ] Reinstall, then uninstall **with** the box ticked. Both `eu.makomc.launcher` folders are gone too.
- [ ] Old name: on a PC that still has the very first "Mako Client" install, installing 0.2.0 removes the old "Mako Client" shortcuts and Apps entry.

## 5. Linux: AppImage replacing 0.1.x

- [ ] Make the 0.2.0 release a normal release (not pre-release) once Windows passed, so `releases/latest/download/latest-linux-x86_64.json` serves 0.2.0. Check the URL in a browser first.
- [ ] Start the 0.1.x launcher with `mako-launcher` (the `install.sh` wrapper). Check for updates. It downloads, verifies and restarts.
- [ ] The file `~/.local/share/mako-client/MakoClient.AppImage` is now the Slint AppImage: same path, still executable (`ls -l`), and Settings → About says 0.2.0.
- [ ] The app menu entry and its icon still work (the window class is `mako-launcher`, so the dock shows one icon, not two).
- [ ] Play: the game starts and reaches a world. If the old launcher had Mesa trouble from bundled libraries (#141), it must not come back: the Slint AppImage bundles no libraries.
- [ ] On a second distro, or a clean VM: run `curl -fsSL https://makoclient.com/install.sh | sh`. The launcher starts. If it fails, run the AppImage from a terminal and note the missing library it names.
- [ ] Without FUSE (`APPIMAGE_EXTRACT_AND_RUN=1`): the launcher starts and the update still replaces the file at `$APPIMAGE`.

## 6. RAM while the game runs

Compare with 0.1.x: its launcher used about 136 MB with the window open and kept only the launcher and WebKit's network process during play (launcher.md, "Window lifecycle").

- [ ] Settings → Game → Launcher while playing: **Hide**. Start the game and wait 1 minute in a world.
- [ ] Windows: Task Manager → Details → add the column "Memory (private working set)". Write down `mako-launcher.exe` with the window open (before Play) and while the game runs. There must be no `msedgewebview2.exe` belonging to the launcher.
- [ ] Linux: `grep -E '^(Rss|Pss)' /proc/$(pgrep -x mako-launcher)/smaps_rollup` before Play and during play. Only one `mako-launcher` process exists.
- [ ] Close the game. The launcher window comes back within about a second, on the Play page, with the right state (no stuck "Running").
- [ ] With "Keep open", the window stays during play and the numbers are as before Play.
- [ ] Put the numbers in launcher.md.

## 7. 0.2.0 → 0.2.1 (Slint to Slint)

This proves the new updater code, which no 0.1.x test covers.

- [ ] Bump `tauri.conf.json` to 0.2.1. Change something small and visible (for example a line in the release notes). Build and sign both platforms as in step 1, publish to Experimental.
- [ ] Windows, delta: on the 0.2.0 install from step 2, Check for updates → the pill shows the same states → restart → About says 0.2.1, data kept, no `.mako-update\journal.json` left.
- [ ] Windows, full: on the 0.2.0 install from step 3 or 4 (or with the file list hidden), the installer path runs with `/P /UPDATE /R` and starts 0.2.1. "Installed apps" shows 0.2.1.
- [ ] Linux: the AppImage replaces itself with 0.2.1 at the same path.
- [ ] Refuse checks: a launcher on 0.2.1 offered 0.2.0 (edit a local copy of `latest.json` and point a test build at it) does nothing; a manifest with a signature from another key is refused with an error in the pill, and the installed launcher is untouched.
- [ ] Release notes: the changelog dialog and What's new show 0.2.1's GitHub release text.

## 8. Signing keys, last checks

- [ ] The Windows `.sig` files were made with the **same** key 0.1.x ships the public key of (step 2 and 3 passing proves this).
- [ ] The Linux AppImage verified with `tools/linux-update.key.pub` (step 5 passing proves this).
- [ ] No private key, password or `.key` file is left in the repo folder, `.local/`, the shell history or the release folder. `git status` is clean.
- [ ] Publish to Stable with `tools\publish-updates.ps1 -Channel stable`. The script takes the files of Experimental, so everybody gets the build that was tried. Then bump `softwareVersion` on the site.

## If something goes wrong

Do not reuse a version number. Publish the last good build again under a higher number (for example the Tauri source as 0.2.2); both updaters accept it ("Rollback" in launcher.md). For the Tauri launcher use a checkout of tag `v0.1.35` with the raised version and the scripts in there: `publish-updates.ps1` of this branch only takes Slint releases. To stop a rollout quickly, put the previous `latest.json` back on the channel.
