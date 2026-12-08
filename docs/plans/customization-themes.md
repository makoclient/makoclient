# Customization and the Theme system (plan)

Status: planned on 2026-11-25. Work started on 2026-12-02 (see "Founder decisions").

## Goal

Mako is the launcher for customization. Players can change almost everything about how Mako looks, in the launcher and in the game. Changes are visual only. Nothing gives a player an advantage over vanilla 1.8.9 (CONTRIBUTING.md, hard rule 5).

Players can upload their own images, video, and fonts. Mako never ships Mojang assets (CONTRIBUTING.md, hard rule 2).

## One Theme system

A **Theme** is one shareable file or one short code. It sets the look of the launcher and the game in one place. Players do not set each part by hand.

### What a theme customizes

| Area | Items | Phase |
| --- | --- | --- |
| Launcher | Accent colors, background (own image, video, animated scene, or spinning panorama), card layout and widgets, font, UI sounds | 1 (accent and image), 2 (layout, font), 3 (video, animated scene, sounds) |
| In game: menus | Mod menu colors, title screen and panorama | 1 (presets), 2 (full) |
| In game: HUD | HUD layout and style, crosshair | 2 |
| In game: other | Chat, tab list | 2 |

Existing pieces to build on:

- In-game themes Mako and Sakura. They pick only the wallpaper today. The menu stays neutral dark glass with one accent (`docs/15-in-game-ui.md`).
- Accent color (default `#27a9e1`).
- Wallpaper and panorama code in `crates/mako-mods/src/config.rs`, `wallpaper.rs` and `panorama.rs`.
- HUD editor and crosshair editor.
- Named profiles with share codes, planned in `docs/15-in-game-ui.md` under "Profiles".

A theme sits on top of profiles. A profile can carry a theme, so a PvP profile and a Skyblock profile can look different.

## Theme file format (idea)

- Versioned JSON with a `theme_version` number. A client refuses a newer major version and says so, instead of guessing.
- Sections per area (`launcher`, `menus`, `hud`, `crosshair`, `chat`, `tab`). Missing sections use the Mako defaults.
- Images, video, fonts, and sounds are stored as files in the bundle, named by their SHA-256 hash. The same file is stored once, and the client checks each hash on load.
- Hard limits on file size, image size, video length, and count of files. The client checks them before it decodes anything.
- No scripts. A theme cannot run code.

Sharing forms:

- **File**: a `.makotheme` bundle (JSON plus assets). Holds everything, including video.
- **Code**: a short text code for small themes with no media. Good for pasting in Discord.

## Never allowed

- **No advantage.** A theme cannot show more than vanilla shows. No see-through walls, no player highlights or outlines, no hitbox or reach changes, no hidden info. Crosshair and HUD options cannot change hit detection.
- **No Mojang assets in themes.** A theme refers to the player's own install (for example the 1.8.9 panorama from the player's jar, as already done). The repo and theme files never contain Mojang textures, sounds, or models.
- **No trackers.** Theme pages and any gallery use no third-party trackers (hard rule 7).
- **No code in themes.** Themes are data only.

## Server control

- Every theme part is turned off by a mod id on `mako:control`, as with other features (see `docs/16-server-mod-control.md`). Servers keep the final say.
- Servers can force a default look where it matters. The crosshair rules already work this way. Other parts follow the same pattern when needed.
- Visual rules still follow the fair-play rule. A server can ask for the default look, but a theme never gives a player an advantage the server could not see.

## Sharing

1. **Phase 2:** file export and import, and share codes for small themes. Same flow as Profiles.
2. **Phase 3:** theme gallery on Peakstone (`docs/14-peakstone.md`). Themes go through review before they are listed. Peakstone's Mako side is a content type. A `mako_theme` type is one option to check when we get there.

## Phases

The founder moved the start before the 1.8.9 closed beta on 2026-12-02. Phase 3 stays after the beta.

| Phase | Scope | Done when |
| --- | --- | --- |
| 1 | Launcher accent and static background image. In-game theme presets (Mako, Sakura, and a few more) that use existing settings. No new file format. | Players pick a launcher accent and background and a preset in game. Both are saved per player. |
| 2 | Full theme file (versioned JSON, assets by hash). HUD, crosshair, chat, and tab list parts. Import and export, and share codes. Profiles can carry a theme. | A player exports a theme, and a friend imports it on Windows and Linux with the same look. |
| 3 | Launcher video backgrounds and animated scenes. Gallery on Peakstone. | Gallery is live. Launcher stays light (see below). |

Phase 3 rule: the launcher must stay light. Video and animated scenes can use a lot of CPU and GPU. We measure idle cost before we ship them, and they have an off switch. The launcher should stay light for players with weak PCs (`docs/wishlist.md`, "Light launcher").

## Founder decisions (2026-12-02)

- Share format: **file plus code**. The `.makotheme` file holds everything. The short code covers small themes without media, for chat.
- Themes go to **Peakstone** as a `mako_theme` content type, after import and export work in the client.
- Work starts now, before the beta. Order of pull requests:
  1. Theme format in `mako-mods` (versioned JSON, share code) and Export and Import buttons on the in-game Themes tab. Covers accent, menu colors, wallpaper choice, panel opacity, crosshair and HUD layout.
  2. Menu color editor: more palette colors than the accent alone, with presets.
  3. `.makotheme` bundle with the player's own wallpaper pictures (assets by SHA-256 hash, size limits).
  4. Launcher reads the same theme: accent and background.
  5. `mako_theme` content type in [../peakstone-api.md](../peakstone-api.md) and in the Peakstone repo, then a gallery.

## Related

- [docs/15-in-game-ui.md](../15-in-game-ui.md): menus, themes, profiles
- [docs/16-server-mod-control.md](../16-server-mod-control.md): server control
- [docs/14-peakstone.md](../14-peakstone.md): marketplace and gallery
- [docs/wishlist.md](../wishlist.md): player requests that touch themes
- [docs/decisions.md](../decisions.md): decisions log

## Ecosystem direction (2026-11-25)

The founder wants Mako to grow into an ecosystem like Steam, not only a launcher with a PLAY button. After the beta, the Theme system becomes part of it:

- **Player profiles**: play time, owned cosmetics, badges (beta tester, early supporter), favourite servers, shared themes and HUD layouts. Profiles are private by default and public only when the player turns it on (many players are under 16; GDPR).
- **Sharing**: themes, HUD layouts and crosshairs can be published to a profile and installed by others in one click.
- **Friends**: online status, current server (only if the friend allows it), party invites.
- **Peakstone**: the marketplace for mods and themes, like a workshop.

## Built so far

- Theme format in `crates/mako-mods/src/theme.rs`: `theme_version` 1, share code `MAKO1.` plus base64url of deflated JSON, and a `.makotheme` zip with `theme.json`. It covers menu theme, wallpaper, accent, panel opacity, crosshair pixels and HUD layout. Assets by hash come in a later change.
- In-game Themes page: Copy code, Paste code, Export file, Folder and Apply for files in the `themes` folder next to the mod settings.

## Skies in themes (2026-12-08)

The founder wants players to make their own skies and to share them with the community.

- Done: Custom sky has a **My picture** choice. Players put PNG, JPG or WebP pictures in the `skies` folder next to the mod settings and pick one on the Custom sky page. A 2:1 panorama covers the whole sky. Any other picture covers the top of the sky and fades out below the horizon. Limits: 32 MB file, 8192 pixels per side, 32 million pixels.
- Next: a theme carries the sky. `theme.json` gets the Custom sky settings, and the `.makotheme` bundle carries the sky picture as an asset by SHA-256 hash, with the same limits. This is part of step 3 in the order above.
- Later: community skies are shared as themes in the Peakstone gallery (phase 3). They go through the same review before they are listed.
