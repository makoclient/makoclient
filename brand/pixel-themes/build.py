import hashlib
import io
import json
import sys
import zipfile
from pathlib import Path

import numpy as np
from PIL import Image
from PIL.PngImagePlugin import PngInfo

LOOKS = {
    "mako": dict(wall="graphite", name="Mako Pixel", text="A quiet mountain lake under a full moon, in pixel art.", tags=["nature", "minimal"],
                 palette=dict(bg="#0b1f45", surface="#123263", surface_hover="#1e4a8a", text="#f4f9ff", text_dim="#a9caf2", accent="#1f8bff", accent_hover="#3093ff", accent_bright="#7cc4ff"),
                 particles=dict(kind="stars", density=16, color="#dceeff", speed=0.4)),
    "sakura": dict(wall="sakura", name="Sakura Pixel", text="Cherry blossoms over a blue lake and a snowy mountain, in pixel art.", tags=["cute", "nature", "seasonal"],
                   palette=dict(bg="#ffe3ec", surface="#fff8fa", surface_hover="#ffcfde", text="#43162c", text_dim="#a03a66", accent="#f0447f", accent_hover="#e63a76", accent_bright="#d62a68"),
                   particles=dict(kind="petals", density=26, color="#ffb7ce", speed=0.6)),
    "autumn": dict(wall="autumn", name="Autumn Pixel", text="Sunset over a red forest, a river and a small cabin, in pixel art.", tags=["cute", "nature", "seasonal"],
                   palette=dict(bg="#ffe8cc", surface="#fffaf2", surface_hover="#ffd6a3", text="#4a1c0c", text_dim="#9a4a1c", accent="#e8541a", accent_hover="#dc4c14", accent_bright="#c4400c"),
                   particles=dict(kind="petals", density=16, color="#f77c43", speed=0.7)),
    "winter": dict(wall="winter", name="Winter Pixel", text="Sunrise over a frozen lake with a small cabin in the snow, in pixel art.", tags=["cute", "nature", "seasonal"],
                   palette=dict(bg="#dcecff", surface="#fafdff", surface_hover="#bfdcff", text="#0e2850", text_dim="#2f62a3", accent="#1f7fe6", accent_hover="#1a74d8", accent_bright="#1263c2"),
                   particles=dict(kind="snow", density=60, color="#ffffff", speed=0.6)),
}
CAPES = {
    "mako": ("moonlit_lake", "Moonlit Lake", "A waterfall under a full moon", "A waterfall runs into a quiet mountain lake. The moon lights the water. Matches the Mako theme.", ["hd", "pixel_art", "nature", "night"]),
    "sakura": ("sakura_lake", "Sakura Lake", "Cherry blossoms over a blue lake", "Cherry blossoms fall on a blue lake below a snowy mountain. Matches the Sakura theme.", ["hd", "pixel_art", "nature", "spring"]),
    "autumn": ("autumn_river", "Autumn River", "A red forest at sunset", "A river runs through a red forest while the sun goes down. Matches the Autumn theme.", ["hd", "pixel_art", "nature", "autumn"]),
    "winter": ("winter_cabin", "Winter Cabin", "A warm cabin by a frozen lake", "Lights glow in a small cabin by a frozen lake at sunrise. Matches the Winter theme.", ["hd", "pixel_art", "nature", "winter"]),
}


def grow(im, k):
    return im.resize((im.width * k, im.height * k), Image.NEAREST)


def webp(im):
    b = io.BytesIO()
    im.save(b, "WEBP", lossless=True, quality=100, method=6)
    return b.getvalue()


def small(a):
    h, w = a.shape[:2]
    cells = a.reshape(16, h // 16, 10, w // 10, 3).transpose(0, 2, 1, 3, 4).reshape(16, 10, -1, 3).astype(float)
    mid = cells.mean(2)
    far = ((cells - mid[:, :, None]) ** 2).sum(-1)
    keep = far.argsort(-1)[:, :, : int(far.shape[-1] * 0.6)]
    c = np.take_along_axis(cells, keep[..., None], 2).mean(2)
    g = c.mean(-1, keepdims=True)
    return np.clip(g + (c - g) * 1.18, 0, 255)


def texture(a):
    f = small(a)
    t = np.zeros((32, 64, 4), np.uint8)
    dark = f.mean((0, 1)) * 0.55
    t[1:17, 1:11, :3] = f
    t[1:17, 0, :3] = f[:, 0] * 0.8
    t[1:17, 11, :3] = f[:, 9] * 0.8
    t[0, 1:11, :3] = f[0] * 0.9
    t[0, 11:21, :3] = f[15] * 0.7
    t[1:17, 12:22, :3] = f[:, ::-1] * 0.3 + dark * 0.7
    t[1:17, 0:22, 3] = 255
    t[0, 1:21, 3] = 255
    return Image.fromarray(t, "RGBA")


raw, out = Path(sys.argv[1]), Path(sys.argv[2])
for d in ("wallpapers", "themes", "capes"):
    (out / d).mkdir(parents=True, exist_ok=True)

for key, look in LOOKS.items():
    im = Image.open(raw / f"wallpaper-{look['wall']}.png").convert("RGB")
    assert im.size == (480, 270)
    (out / "wallpapers" / f"{look['wall']}.webp").write_bytes(webp(grow(im, 8)))
    pic, file = webp(grow(im, 4)), f"{key}-pixel.webp"
    theme = dict(theme_version=1, name=look["name"], author="Mako", description=look["text"], tags=look["tags"],
                 launcher=dict(palette=look["palette"], background=dict(kind="image", file=file), fit="cover", particles=look["particles"]),
                 assets={file: hashlib.sha256(pic).hexdigest()})
    with zipfile.ZipFile(out / "themes" / f"{key}-pixel.makotheme", "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr(zipfile.ZipInfo("theme.json", (2026, 12, 30, 0, 0, 0)), json.dumps(theme, indent=2), zipfile.ZIP_DEFLATED)
        z.writestr(zipfile.ZipInfo(f"assets/{file}", (2026, 12, 30, 0, 0, 0)), pic, zipfile.ZIP_DEFLATED)

for n, (key, (item, label, hint, about, tags)) in enumerate(CAPES.items()):
    im = Image.open(raw / f"cape-{key}.png").convert("RGB")
    assert im.size == (150, 240)
    grow(im, 16).save(out / "capes" / f"{key}-4k.png", optimize=True)
    d = out / "capes" / item
    d.mkdir(exist_ok=True)
    texture(np.array(im)).save(d / "texture.png", optimize=True)
    info = PngInfo()
    info.add_text("frame_ms", "1000")
    im.convert("RGBA").save(d / "hd.png", pnginfo=info, optimize=True)
    cape = dict(item=item, label=label, hint=hint, locked="Buy it in the Store", about=about, order=100 + 10 * n, category="cape",
                tags=tags, added="2026-12-30", creator=None, collection=None, source="coins", price_coins=800)
    (d / "cape.json").write_text(json.dumps(cape, indent=2) + "\n", encoding="utf-8", newline="\n")
