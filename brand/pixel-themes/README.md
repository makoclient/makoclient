# Pixel themes

The four Mako themes in one pixel-art style, each with a matching cape. The pictures are the theme pictures of the game and the website since 0.2.1 (copies of `wallpapers/` are in `docs/images/wallpapers` and `web/assets/wallpapers`). The `.makotheme` files are built into the launcher as its Mako, Sakura, Autumn and Winter themes. The capes are not published yet.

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

## Publish the capes

The capes are sold for Mako Coins. The price is not fixed yet, `cape.json` says 800.

Players get them from the Mako server, through the admin dashboard. No client update is needed.

1. In PowerShell 7, from the repository root, pack the four folders:
   ```
   Compress-Archive -Path brand\pixel-themes\capes\moonlit_lake, brand\pixel-themes\capes\sakura_lake, brand\pixel-themes\capes\autumn_river, brand\pixel-themes\capes\winter_cabin -DestinationPath $env:TEMP\theme-capes.zip -Force
   ```
2. Open `https://admin.makoclient.com`, page Cosmetics, Upload, and choose the zip. The four capes appear as drafts with the price from `cape.json`.
3. Open each cape, check the picture and the price, and choose Publish.

Players see them in the Store of the game after the next start of the game.

`tools/publish-cosmetics.ps1` writes the old list on `updates.makoclient.com`. Only versions up to 0.1.35 read it, and they cannot buy these capes, so do not use it for them.
