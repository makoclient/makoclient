# Product

## Minecraft versions

| Order | Version | Protocol | When |
| --- | --- | --- | --- |
| 1 | 1.8.9 | 47 | First. The main PvP community. Horizon does not have it. |
| 1 | 1.21.11 | 774 (confirmed 2026-11-13) | **Also at release.** Early access ships 1.8.9 and 1.21.11 together. |
| 2 | 26.x (current) | to check | After release. |

These three are the targets. No other versions are planned. **Release (early access) needs 1.8.9 and 1.21.11.** 26.x comes after release.

1.21.11 and 26.x also differ in protocol and rendering. Every version is its own work.

## Platforms

| Platform | When | Tested by | Notes |
| --- | --- | --- | --- |
| Windows 10/11 x64 | Day 1 | Founder (PC) | DX12 and Vulkan |
| Linux x64 | **Day 1** | Founder (laptop) | Vulkan, OpenGL fallback. X11 and Wayland. |
| Linux ARM64 | Before early access | Raspberry Pi 4/5 as the proof machine | Vulkan (v3dv on the Pi). A `linux-aarch64` AppImage, built on an ARM64 machine. Gameplay on a real Pi still has to be checked. |
| Windows 11 ARM64 | Before early access | When we have an ARM Windows machine | DX12 and Vulkan. Same portable zip and NSIS installer, named `windows-arm64`, built on that machine. |
| macOS (Apple Silicon and Intel) | Code is in, not released yet | CI; no one has played on a Mac yet | Metal. An Apple Developer account (99 USD/year) is optional: without notarization, macOS asks the player to allow the app once. |

- ARM64 and x64 packages are built on a machine of that architecture with the release scripts. GitHub Actions is not used for this while it is unpaid. macOS builds come from GitHub's Macs; we do not need to own a Mac, only test on one.
- Linux packages: AppImage and `.deb` at launch. Flatpak later. ARM64 ships as AppImage first.
- Windows installer: our own NSIS script (until 0.1.35 the Tauri bundler).

## Multiplayer only

Singleplayer is an in-memory Rust overworld. It is not a full copy of the official world.
We still need exact movement, interaction, rendering and server state.

## PvP features (MVP)

- Keystrokes, CPS, FPS, ping
- Armor HUD, potion HUD
- Toggle sprint / sneak
- Zoom
- **Freelook** (look around without turning the player). Only where the server allows it.
- HUD editor (drag and drop)
- Crosshair editor
- **Built-in optimization:** the native engine is the optimization. Ideas like those in Sodium, Lithium or FerriteCore (faster rendering, logic, less RAM) live in the core. Ideas only, never their code.

## Social features

- Friends and online status ("playing on Hypixel").
- Parties and one-click server invites.
- Chat between friends.
- Respects restrictions on child Xbox accounts (see [08-legal.md](08-legal.md)).

## Server API

Servers can disable features (for example freelook or a minimap), like Lunar's Apollo. Servers trust us and do not ban us. Every feature a server can turn off is listed in [server-control-features.md](server-control-features.md).

## Mods

Minecraft has a huge number of mods. We take **ideas** from them.

- Features and ideas are not protected. We write them again from scratch from a description and video (fast with AI).
- A general Java → Rust converter is not realistic. Mods use Minecraft internals (Mixins, Fabric API) that do not exist in our engine.
- Realistic: **AI port of one mod at a time** to our mod API.
- Original Java mods do not run in our engine. The launcher's mod store offers only our own mods.
- Mods run in a **WASM sandbox** (proposal): a mod cannot steal the account or read files. See [05-security.md](05-security.md).
- Authors can upload **their own** mods to the store (like Modrinth).

Rules by the original mod's license: [08-legal.md](08-legal.md#mods-and-licenses).

## UI

- **Launcher:** [Slint](https://slint.dev), pure Rust without a web view, since 0.2.0 (before: Tauri). Feather's launcher is Electron (its `.exe` is 214 MB); ours has 26 MB.
- **In-game UI:** our own, on wgpu.
- Feather's launcher is a UX reference only. We look at it and run it. We do not copy its code, assets or design 1:1.
