# Pixel themes

The four Mako themes in one pixel-art style, each with a matching cape. The maintainer decides if they replace the current theme pictures. None of this is in the game yet.

![The four themes with their capes](overview.webp)

| Theme | Picture (3840 × 2160) | Launcher theme | Cape (2400 × 3840) | Cape for the game |
| --- | --- | --- | --- | --- |
| Mako | [graphite.webp](wallpapers/graphite.webp) | [mako-pixel.makotheme](themes/mako-pixel.makotheme) | [mako-4k.png](capes/mako-4k.png) | [Moonlit Lake](capes/moonlit_lake) |
| Sakura | [sakura.webp](wallpapers/sakura.webp) | [sakura-pixel.makotheme](themes/sakura-pixel.makotheme) | [sakura-4k.png](capes/sakura-4k.png) | [Sakura Lake](capes/sakura_lake) |
| Autumn | [autumn.webp](wallpapers/autumn.webp) | [autumn-pixel.makotheme](themes/autumn-pixel.makotheme) | [autumn-4k.png](capes/autumn-4k.png) | [Autumn River](capes/autumn_river) |
| Winter | [winter.webp](wallpapers/winter.webp) | [winter-pixel.makotheme](themes/winter-pixel.makotheme) | [winter-4k.png](capes/winter-4k.png) | [Winter Cabin](capes/winter_cabin) |

The pictures have the same names as the current ones in `docs/images/wallpapers`.

## Style

- Bright, clear colours. Never grey, grey-green or dark plum launcher panels.
- Mako is a deep blue night. Sakura, Autumn and Winter are light.
- No animals as the main thing. Only a tiny shark fin and a few birds far away.
- On the capes the main things stand on the sides, never in the middle.

All art is our own and comes from `draw.py`.

## Try them

- Launcher: Settings, Appearance, import a `.makotheme` file. Works in the Slint launcher.
- Game: Themes page, Folder, copy a `.makotheme` file into that folder.

## Make the files again

Needs Python with `numpy`, `opencv-python` and `pillow`.

```
mkdir raw
python draw.py wallpaper raw
python draw.py cape raw
python build.py raw .
```

## If the maintainer says yes

1. Copy `wallpapers/*.webp` over `docs/images/wallpapers/*.webp` and `web/assets/wallpapers/*.webp`. Update the table in `docs/images/wallpapers/README.md`.
2. Change the menu colours in `crates/mako-mods/src/game_theme.rs` to the ones in `build.py`. The Sakura panel is dark plum now.
3. Use a weaker shade over a theme picture in `crates/mako-launcher-slint/ui/pages/play.slint`. The shade makes the pictures look grey.
4. Make new website pictures of the menus. Change "8 themes" to 4 in `web/index.html` and `web/llms.txt`.
5. Add a row to `docs/decisions.md`. Dev build first, then a release.
6. Publish the capes as described in [../capes/README.md](../capes/README.md).
