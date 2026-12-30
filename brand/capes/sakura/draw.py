import math
import sys

import cv2
import numpy as np

W, H = 150, 240
BAYER = np.array(
    [[0, 32, 8, 40, 2, 34, 10, 42], [48, 16, 56, 24, 50, 18, 58, 26], [12, 44, 4, 36, 14, 46, 6, 38], [60, 28, 52, 20, 62, 30, 54, 22],
     [3, 35, 11, 43, 1, 33, 9, 41], [51, 19, 59, 27, 49, 17, 57, 25], [15, 47, 7, 39, 13, 45, 5, 37], [63, 31, 55, 23, 61, 29, 53, 21]], np.float32) / 64 + 1 / 128
BAY = np.tile(BAYER, (H // 8 + 1, W // 8 + 1))[:H, :W]
YY, XX = np.mgrid[0:H, 0:W].astype(np.float32)
SS = 8


def C(h):
    if not isinstance(h, str):
        return np.asarray(h, np.uint8)
    h = h.lstrip("#")
    return np.array([int(h[i : i + 2], 16) for i in (0, 2, 4)], np.uint8)


BARK = ["#23102b", "#3a1a3a", "#57294b", "#7b3f5f", "#a56277", "#d39a9c"]


class Layer:
    def __init__(self, fill=None):
        self.rgb = np.zeros((H, W, 3), np.uint8)
        self.on = np.zeros((H, W), bool)
        if fill is not None:
            self.rgb[:] = C(fill)
            self.on[:] = True

    def put(self, mask, color):
        if color is None:
            return
        self.rgb[mask] = color[mask] if isinstance(color, np.ndarray) and color.ndim == 3 else C(color)
        self.on |= mask

    def px(self, x, y, color):
        x, y = int(x), int(y)
        if 0 <= x < W and 0 <= y < H:
            self.rgb[y, x] = C(color)
            self.on[y, x] = True

    def over(self, other):
        self.rgb[other.on] = other.rgb[other.on]
        self.on |= other.on
        return self

    def copy(self):
        o = Layer()
        o.rgb, o.on = self.rgb.copy(), self.on.copy()
        return o


def poly(pts, thr=0.5):
    p = np.asarray(pts, np.float64)
    im = np.zeros((H * SS, W * SS), np.uint8)
    cv2.fillPoly(im, [np.round(p * SS).astype(np.int32)], 255)
    return cv2.resize(im, (W, H), interpolation=cv2.INTER_AREA) >= 255 * thr


def disc(cx, cy, r, ry=None):
    ry = r if ry is None else ry
    return ((XX + 0.5 - cx) / r) ** 2 + ((YY + 0.5 - cy) / ry) ** 2 <= 1


def rect(x0, y0, x1, y1):
    return (XX >= x0) & (XX < x1) & (YY >= y0) & (YY < y1)


def catmull(ctrl, n):
    c = np.asarray(ctrl, np.float64)
    c = np.concatenate([2 * c[:1] - c[1:2], c, 2 * c[-1:] - c[-2:-1]])
    seg = len(c) - 3
    t = np.linspace(0, seg, n)
    i = np.minimum(t.astype(int), seg - 1)
    f = (t - i)[:, None]
    a, b, d, e = c[i], c[i + 1], c[i + 2], c[i + 3]
    return 0.5 * (2 * b + (d - a) * f + (2 * a - 5 * b + 4 * d - e) * f**2 + (3 * b - a - 3 * d + e) * f**3)


def noise1(n, cell, seed, octaves=4, gain=0.5):
    rng = np.random.default_rng(seed)
    x = np.arange(n)
    out = np.zeros(n)
    a = 1.0
    for o in range(octaves):
        c = max(1.0, cell / 2**o)
        m = int(n / c) + 4
        g = rng.uniform(-1, 1, m)
        q = x / c
        i = q.astype(int)
        f = q - i
        f = f * f * (3 - 2 * f)
        out += a * (g[i] * (1 - f) + g[i + 1] * f)
        a *= gain
    return out


def noise2(cell, seed, octaves=3, gain=0.5, sx=1.0, sy=1.0):
    rng = np.random.default_rng(seed)
    out = np.zeros((H, W), np.float32)
    a = tot = 0.0
    a = 1.0
    for o in range(octaves):
        c = max(1.0, cell / 2**o)
        g = rng.normal(size=(int(H / (c * sy)) + 3, int(W / (c * sx)) + 3)).astype(np.float32)
        out += a * cv2.resize(g, (W, H), interpolation=cv2.INTER_CUBIC)
        tot += a * a
        a *= gain
    return out / math.sqrt(tot)


def ridge(ctrl, amp=3.0, cell=22, seed=0, octaves=4, gain=0.55):
    c = np.asarray(ctrl, float)
    x = np.arange(W) + 0.5
    k = np.interp(x, c[:, 0], c[:, 1])
    return k + noise1(W, cell, seed, octaves, gain) * amp


def branch(layer, ctrl, r0, r1, seed=0, tones=BARK, light=(-0.6, -0.75), n=420, rough=0.16, ease=1.0, grain=0.55, outline=True, dither=0.5):
    p = catmull(ctrl, n)
    s = np.linspace(0, 1, n)
    r = r0 + (r1 - r0) * s**ease
    r = r * (1 + rough * noise1(n, n / 9, seed, 3) * (r > 1.2))
    t = np.gradient(p, axis=0)
    t /= np.linalg.norm(t, axis=1, keepdims=True) + 1e-9
    nx, ny = -t[:, 1], t[:, 0]
    lo = np.floor((p - r[:, None]).min(0)).astype(int) - 2
    hi = np.ceil((p + r[:, None]).max(0)).astype(int) + 3
    x0, y0, x1, y1 = max(0, lo[0]), max(0, lo[1]), min(W, hi[0]), min(H, hi[1])
    if x1 <= x0 or y1 <= y0:
        return
    xs, ys = (XX[y0:y1, x0:x1] + 0.5)[..., None], (YY[y0:y1, x0:x1] + 0.5)[..., None]
    dx, dy = xs - p[:, 0], ys - p[:, 1]
    d = np.hypot(dx, dy)
    q = d / np.maximum(r, 0.52)
    i = q.argmin(-1)
    m = np.take_along_axis(q, i[..., None], -1)[..., 0] <= 1.0
    cross = np.take_along_axis(dx * nx + dy * ny, i[..., None], -1)[..., 0] / np.maximum(r[i], 0.6)
    lx, ly = np.array(light) / np.hypot(*light)
    facing = cross * (nx[i] * lx + ny[i] * ly)
    g = noise2(5, seed + 7, 3, 0.7)[y0:y1, x0:x1] * grain * 0.45
    band = np.sin(s[i] * n / 7.0 + cross * 1.4 + 3 * noise1(n, 40, seed + 2)[i]) * 0.20
    v = 0.42 + 0.60 * facing + (g + band) * np.clip(r[i] / 3.5, 0, 1)
    nt = len(tones)
    k = np.clip(np.floor(v * (nt - 1) + (BAY[y0:y1, x0:x1] - 0.5) * dither), 0, nt - 1).astype(int)
    if outline:
        k = np.where((facing < -0.62) & (r[i] > 1.4), 0, k)
    col = np.stack([C(c) for c in tones])[k]
    layer.rgb[y0:y1, x0:x1][m] = col[m]
    layer.on[y0:y1, x0:x1] |= m
    return p, r


def stamp(layer, art, x, y, table, clip=None):
    h, w = len(art), max(len(r) for r in art)
    x, y = int(round(x - w / 2)), int(round(y - h / 2))
    for j, row in enumerate(art):
        for i, ch in enumerate(row):
            if ch in table and table[ch] is not None:
                xx, yy = x + i, y + j
                if 0 <= xx < W and 0 <= yy < H and (clip is None or clip[yy, xx]):
                    layer.rgb[yy, xx] = C(table[ch])
                    layer.on[yy, xx] = True


def line(layer, a, b, color, w=0.5):
    n = int(max(abs(b[0] - a[0]), abs(b[1] - a[1])) * 2) + 2
    for t in np.linspace(0, 1, n):
        x, y = a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t
        if w <= 0.6:
            layer.px(x, y, color)
        else:
            layer.put(disc(x, y, w), color)


def save(layer_or_rgb, path, k=4):
    a = layer_or_rgb.rgb if isinstance(layer_or_rgb, Layer) else layer_or_rgb
    im = cv2.resize(a, (W * k, H * k), interpolation=cv2.INTER_NEAREST)
    cv2.imwrite(path, im[..., ::-1], [cv2.IMWRITE_PNG_COMPRESSION, 9])


def outline(layer, color, mask=None):
    m = layer.on if mask is None else mask
    p = np.pad(m, 1)
    ring = (p[:-2, 1:-1] | p[2:, 1:-1] | p[1:-1, :-2] | p[1:-1, 2:]) & ~m
    layer.put(ring, color)


PINK = ("#fdf1ee", "#f9dee2", "#f0bdcb", "#df95ad", "#bb698b", "#864465")
GOLD = ("#f5e0b4", "#e0bb84", "#a97d5e")
RED = ("#dca3a5", "#c47586", "#a4566e", "#77394f", "#2a2030")
MIST = dict(sky=("#c3b0b5", "#c9b7ba", "#d0c0c0"), cloud=("#d5c7c6", "#e0d4d0"), moon=("#f5eadf", "#ebdad1"), halo=("#dacbc8", "#d0c0c1"),
            hills=(("#bcaab3", "#c5b5bb"), ("#ab98a6", "#b6a4af"), ("#988496", "#a591a1"), ("#836f84", "#917d91")), water=("#bfadb4", "#d1c2c3", "#aa97a5"),
            bark=("#1f1825", "#2c2432", "#403545", "#5a4c5e", "#79677a"))
ROSE = dict(sky=("#bd9da8", "#c7a9b1", "#d2b7bb"), cloud=("#d9c1c4", "#e6d3d2"), moon=("#f8ebe1", "#eedad2"), halo=("#dfc8c9", "#d5babf"),
            hills=(("#bfa1ae", "#c9aeb8"), ("#ac8c9f", "#b89aaa"), ("#95758c", "#a28397"), ("#7b5d78", "#8a6b84")), water=("#c0a2ae", "#d5bcc1", "#a98a9c"),
            bark=("#211723", "#30232f", "#463441", "#624b5a", "#826677"))
DUSK = dict(sky=("#917f99", "#9e8ca2", "#ac99a9"), cloud=("#b4a2b0", "#c4b3bd"), moon=("#f5e4dc", "#e9d2cd"), halo=("#bba9b5", "#ad9bab"),
            hills=(("#93829c", "#9f8ea4"), ("#807090", "#8d7c99"), ("#6b5c7d", "#79698a"), ("#554769", "#645577")), water=("#8d7c98", "#a897aa", "#786887"),
            bark=("#18121f", "#251d2e", "#382d44", "#52445d", "#70607a"))
NIGHT = dict(sky=("#3d344f", "#453b57", "#4e4360"), cloud=("#574b68", "#655877"), moon=("#f6e9df", "#e8d5ce"), halo=("#5f5270", "#534764"),
             hills=(("#42384f", "#4b4059"), ("#382f47", "#403650"), ("#2e263c", "#362d45"), ("#241d30", "#2b2338")), water=("#3b324c", "#5b4e6c", "#30283f"),
             bark=("#120e18", "#1d1725", "#2d2437", "#43374e", "#5d4e68"))


def cdisc(x, y, r):
    m = disc(x, y, r)
    for axis in (1, 0):
        n = m.sum(axis)
        idx = np.nonzero(n)[0]
        for i in (idx[0], idx[-1]) if len(idx) else ():
            if n[i] < max(3, r * 0.32):
                if axis == 1:
                    m[i] = False
                else:
                    m[:, i] = False
    return m


def steps(L, ys, colors, amp=2.0, cell=34, seed=0, mask=None):
    m = np.ones((H, W), bool) if mask is None else mask
    L.put(m, colors[0])
    for i, (y, c) in enumerate(zip(ys, colors[1:])):
        L.put(m & (YY >= np.round(y + noise1(W, cell, seed + i, 3) * amp)[None]), c)


def cloud(L, x, y, w, P, seed=0, h=4, lit=True, n=0):
    rng = np.random.default_rng(seed)
    m = rect(round(x - w * 0.30), y + 1, round(x + w * 0.24), y + 2)
    l, r = x - w / 2, x + w / 2
    for j in range(int(h)):
        m |= rect(round(l), y - j, round(r), y - j + 1)
        k = 0.10 if j == 0 else 0.13
        l, r = l + w * rng.uniform(k, k + 0.09), r - w * rng.uniform(k, k + 0.09)
        if r - l < 9:
            break
    L.put(m, P["cloud"][0])
    if lit:
        L.put(m & ~np.roll(m, 1, 0), P["cloud"][1])


def tidy(m, rounds=2):
    for _ in range(rounds):
        q = np.pad(m, 1)
        n = q[:-2, 1:-1].astype(int) + q[2:, 1:-1] + q[1:-1, :-2] + q[1:-1, 2:]
        m = (m & (n >= 2)) | (~m & (n >= 3))
    return m


def moon_on(L, x, y, r, P, halo=(4, 9), marks=True, seed=0):
    for h, c in zip(reversed(halo), reversed(P["halo"])):
        L.put(cdisc(x, y, r + h), c)
    m = cdisc(x, y, r)
    L.put(m, P["moon"][0])
    if marks:
        rng = np.random.default_rng(seed)
        for _ in range(6):
            a, q, s = rng.uniform(-0.5, 2.4), math.sqrt(rng.random()) * r * 0.72, rng.uniform(0.07, 0.19) * r
            L.put(m & disc(x + math.cos(a) * q, y + math.sin(a) * q, s, s * 0.8), P["moon"][1])
        L.put(m & ~disc(x - r * 0.10, y - r * 0.12, r * 1.02), P["moon"][1])
    return m


def hill(L, ctrl, tones, fog=None, amp=2.2, cell=18, seed=0, edge=True, bottom=H, trees=None):
    top = np.round(ridge(ctrl, amp, cell, seed, 4, 0.5))
    m = (YY >= top[None]) & (YY < bottom)
    if trees:
        rng = np.random.default_rng(seed + 50)
        for _ in range(trees[0]):
            x, r = rng.uniform(0, W), rng.uniform(trees[1], trees[2])
            y = top[int(x)]
            m |= disc(x, y - r * 0.4, r, r * 0.85) & (YY < bottom)
            m |= disc(x + r * rng.uniform(-0.6, 0.6), y - r * 1.0, r * 0.62) & (YY < bottom)
    L.put(m, tones[0])
    if edge:
        L.put(m & ~np.roll(m, 1, 0) & ~np.roll(m, 1, 1), mix(tones[0], "#f7e8e4", 0.16))
    if fog is not None:
        f = np.round(fog + noise1(W, 26, seed + 5, 3) * 2.6)
        L.put(m & (YY >= f[None]), tones[1])
        L.put(m & (YY >= (f + 7 + noise1(W, 20, seed + 8, 3) * 2.2)[None]), mix(tones[1], "#f7e8e4", 0.12))
    return top


def mix(a, b, t):
    v = C(a).astype(float) * (1 - t) + C(b).astype(float) * t
    return "#%02x%02x%02x" % tuple(int(round(q)) for q in v)


def lake(L, y0, P, seed=0, depth=30, amount=0.45, bottom=H):
    src = L.rgb.copy()
    rng = np.random.default_rng(seed)
    w = C(P["water"][0]).astype(float)
    m = (YY >= y0) & (YY < bottom)
    L.put(m, P["water"][0])
    off = 0
    for i in range(depth):
        y = y0 + i
        if y >= bottom:
            break
        if i % 2 == 0:
            off = int(rng.integers(-1, 2)) * (1 + i // 12)
        if i > 8 and rng.random() < i / depth * 0.75:
            continue
        L.rgb[y] = (np.roll(src[max(0, int(y0 - 1 - i * 1.25))], off, 0) * amount + w * (1 - amount)).astype(np.uint8)
    L.put(rect(0, y0, W, y0 + 1), P["water"][1])


def ripples(L, y0, y1, n, color, seed=0, lmin=4, lmax=16, x0=0, x1=W, two=0.3):
    rng = np.random.default_rng(seed)
    for _ in range(n):
        f = rng.random()
        y = int(y0 + (y1 - y0) * f)
        ln = rng.uniform(lmin, lmax) * (0.55 + 0.6 * f)
        x = rng.uniform(x0, x1)
        L.put(rect(round(x - ln / 2), y, round(x + ln / 2), y + 1), color)
        if rng.random() < two:
            L.put(rect(round(x - ln * 0.2), y + 1, round(x + ln * 0.35), y + 2), color)


def glade(L, x, y0, y1, w0, w1, P, seed=0):
    rng = np.random.default_rng(seed)
    y = y0
    while y < y1:
        f = (y - y0) / (y1 - y0)
        w = (w0 + (w1 - w0) * f) * rng.uniform(0.55, 1.0)
        c = x + rng.uniform(-0.12, 0.12) * w
        L.put(rect(round(c - w), y, round(c + w), y + 1), P["water"][1])
        if rng.random() < 0.75:
            L.put(rect(round(c - w * 0.55), y, round(c + w * 0.5), y + 1), P["moon"][0])
        y += int(rng.integers(2, 4)) + int(f * 2)


def thin(points):
    px = []
    for x, y in points:
        q = (int(math.floor(x)), int(math.floor(y)))
        if not px or px[-1] != q:
            px.append(q)
    out = []
    for i, b in enumerate(px):
        if out and i < len(px) - 1:
            a, c = out[-1], px[i + 1]
            if (a[0] == b[0] or a[1] == b[1]) and (c[0] == b[0] or c[1] == b[1]) and a[0] != c[0] and a[1] != c[1]:
                continue
        out.append(b)
    return out


def limb(L, ctrl, r0, r1, P, seed=0, rough=0.11, grain=0.15):
    res = branch(L, ctrl, r0, max(r1, 0.9), seed, tones=P["bark"][:4], n=460, rough=rough, grain=grain, dither=0.0)
    if res is None:
        return
    p, r = res
    t = np.gradient(p, axis=0)
    size = np.linalg.norm(t, axis=1)
    t /= size[:, None] + 1e-9
    rng = np.random.default_rng(seed + 77)
    for _ in range(int((size * np.clip(r - 2, 0, None)).sum() / 15)):
        i = int(rng.integers(len(p)))
        if r[i] < 2.6 or not (0 <= p[i, 0] < W and 0 <= p[i, 1] < H):
            continue
        nx, ny = -t[i, 1], t[i, 0]
        if nx * -0.6 + ny * -0.75 < 0:
            nx, ny = -nx, -ny
        c = rng.uniform(-0.70, 0.80)
        ln = min(rng.uniform(0.18, 0.42) * r[i], (0.92 - abs(c)) * r[i])
        if ln < 0.8:
            continue
        x, y = p[i, 0] + nx * c * r[i], p[i, 1] + ny * c * r[i]
        col = P["bark"][4] if c > 0.30 else P["bark"][3] if c > -0.15 else P["bark"][2]
        line(L, (x - nx * ln, y - ny * ln), (x + nx * ln, y + ny * ln), col)


def twig(L, ctrl, P, w=1):
    for x, y in thin(catmull(ctrl, 240)):
        L.px(x, y, P["bark"][1])
        if w > 1:
            L.px(x, y + 1, P["bark"][0])


def sakura(L, x, y, R, rot=-math.pi / 2, dim=0, squash=1.0, tilt=0.0, pink=PINK, gold=True):
    k = 7
    b = int(R + 2)
    x0, y0 = int(math.floor(x)) - b, int(math.floor(y)) - b
    n = 2 * b + 1
    g = (np.arange(n * k) + 0.5) / k
    X, Y = np.meshgrid(g + x0 - x, g + y0 - y)
    ct, st = math.cos(tilt), math.sin(tilt)
    A, B = (X * ct + Y * st) / squash, -X * st + Y * ct
    X, Y = A * ct - B * st, A * st + B * ct
    cov = np.zeros((5, n, n))
    for i in range(5):
        a = rot + i * 2 * math.pi / 5
        u, v = X * math.cos(a) + Y * math.sin(a), -X * math.sin(a) + Y * math.cos(a)
        wd = 0.40 * R * np.sin(np.clip(u / (1.02 * R), 0, 1) ** 0.80 * 2.45) ** 0.8
        q = (np.abs(v) <= wd) & (u > 0) & (u <= R)
        if R >= 4:
            q &= ~((u > 0.80 * R) & (np.abs(v) < (u - 0.80 * R) * 0.62))
        cov[i] = q.reshape(n, k, n, k).mean((1, 3))
    own = cov.argmax(0)
    on = cov.sum(0) >= 0.48
    rho = np.hypot(X, Y).reshape(n, k, n, k).mean((1, 3)) / R
    last = len(pink) - 1
    for j in range(n):
        for i in range(n):
            if not on[j, i]:
                continue
            a = rot + own[j, i] * 2 * math.pi / 5
            f = -0.6 * math.cos(a) - 0.8 * math.sin(a)
            t = 1 if f > -0.10 else 2
            if f > 0.35 and rho[j, i] > 0.55 and R >= 4.5:
                t = 0
            if rho[j, i] < 0.40 and R >= 4.5:
                t += 1
            right = i + 1 < n and on[j, i + 1]
            down = j + 1 < n and on[j + 1, i]
            if R >= 3.2 and ((right and own[j, i + 1] != own[j, i]) or (down and own[j + 1, i] != own[j, i])) and rho[j, i] > 0.22:
                t = max(t + 1, 3)
            elif R >= 4.5 and not (right and down) and f < 0.2:
                t = max(t, 3)
            L.px(x0 + i, y0 + j, pink[min(last, t + dim)])
    c = max(0.75, R * 0.17)
    L.put(disc(x, y, c), pink[min(last, 4 + dim)])
    if gold and R >= 4.2:
        m = 5 if R < 8 else 10
        for i in range(m):
            a = rot + math.pi / 5 + i * 2 * math.pi / m
            q = R * (0.36 if m == 5 or i % 2 == 0 else 0.27)
            u, v = math.cos(a) * q, math.sin(a) * q
            uu, vv = (u * ct + v * st) * squash, -u * st + v * ct
            L.px(x + uu * ct - vv * st, y + uu * st + vv * ct, GOLD[0] if not dim else GOLD[1])


def bud_at(L, x, y, a, P, r=1.7):
    dx, dy = math.cos(a), math.sin(a)
    L.put(disc(x + dx * r * 0.6, y + dy * r * 0.6, r * 0.9), PINK[3])
    L.put(disc(x + dx * r * 0.4 - 0.5, y + dy * r * 0.4 - 0.6, r * 0.55), PINK[2])
    L.put(disc(x - dx * r * 0.55, y - dy * r * 0.55, r * 0.62), PINK[5])


def posy(L, x, y, R, n, seed, P, buds=2, small=2, down=0.3):
    rng = np.random.default_rng(seed)
    base = rng.uniform(0, 6.28)
    back = []
    for i in range(n - 1):
        a = base + i * 2 * math.pi / max(n - 1, 1) + rng.uniform(-0.3, 0.3)
        r = R * rng.uniform(0.62, 0.84)
        q = (R + r) * rng.uniform(0.68, 0.80)
        back.append((x + math.cos(a) * q, y + math.sin(a) * q * 0.86, r, a))
    for i in range(buds):
        a = rng.uniform(down, math.pi - down)
        q = R * rng.uniform(1.75, 2.2)
        bx, by = x + math.cos(a) * q, y + math.sin(a) * q
        for px_, py_ in thin(catmull([(x, y), (x + math.cos(a) * q * 0.5 + 0.8, y + math.sin(a) * q * 0.5), (bx, by)], 40)):
            L.px(px_, py_, PINK[5])
        bud_at(L, bx, by, a, P, rng.uniform(1.5, 2.0))
    for i in range(small):
        a = rng.uniform(0, 6.28)
        q = R * rng.uniform(1.5, 1.95)
        sakura(L, math.floor(x + math.cos(a) * q) + 0.5, math.floor(y + math.sin(a) * q * 0.8) + 0.5, rng.choice([2.3, 2.7]), rng.choice([-1, 1]) * math.pi / 2, 1)
    for bx, by, r, a in back:
        sakura(L, bx, by, r, rng.uniform(0, 6.28), 1 if math.sin(a) > -0.2 else 0, rng.uniform(0.72, 0.95), a)
    sakura(L, x, y, R, rng.uniform(0, 6.28), 0)


def tiny(L, pts):
    for x, y, r, d in pts:
        sakura(L, math.floor(x) + 0.5, math.floor(y) + 0.5, r, (-1 if (int(x) + int(y)) % 2 else 1) * math.pi / 2, d)


FALL = [["ab"], ["a ", "ab"], ["ab", " b"], [" ab", "ab "], ["aab", " b "], ["ab ", "aab"]]


def drift(L, n, seed, avoid=None, y0=10, y1=H - 4):
    rng = np.random.default_rng(seed)
    pts = []
    while len(pts) < n:
        x, y = rng.uniform(4, W - 4), rng.uniform(y0, y1)
        if all((x - a) ** 2 + (y - b) ** 2 > 19**2 for a, b in pts) and (avoid is None or not avoid(x, y)):
            pts.append((x, y))
    for i, (x, y) in enumerate(pts):
        t = int(rng.integers(0, 3))
        stamp(L, FALL[int(rng.integers(0, len(FALL)))], x, y, {"a": PINK[t], "b": PINK[t + 1]})


def tufts(L, top, P, n, seed, x0=0, x1=W, hmin=3, hmax=8, colors=None):
    rng = np.random.default_rng(seed)
    colors = colors or (P["bark"][1], P["bark"][2], P["bark"][3])
    for _ in range(n):
        x = rng.uniform(x0, x1)
        if not 0 <= x < W:
            continue
        c = colors[int(rng.integers(len(colors)))]
        for q in (-1.4, -0.4, 0.6, 1.5):
            h = rng.uniform(hmin, hmax) * (1 - 0.18 * abs(q))
            for j in range(int(h)):
                xx = x + q * (0.6 + 0.16 * j)
                i = int(np.clip(x, 0, W - 1))
                L.px(xx, top[i] - j + 1, c)


def mound(L, ctrl, P, seed=0, amp=1.4, cell=12):
    top = np.round(ridge(ctrl, amp, cell, seed, 3, 0.5))
    b = P["bark"]
    m = YY >= top[None]
    L.put(m, b[1])
    L.put(m & (YY < (top + 2)[None]), b[3])
    n = noise2(13, seed + 2, 3, 0.55, 2.2, 0.8)
    L.put(m & (YY >= (top + 2)[None]) & (n > 0.55), b[2])
    L.put(m & (YY >= (top + 5)[None]) & (n < -0.9), b[0])
    return top


def tree(P=MIST):
    L = Layer()
    steps(L, (58, 118), P["sky"], 5, 40, 3)
    moon_on(L, 101.5, 96.5, 24, P, seed=4)
    cloud(L, 118, 111, 62, P, 3, 4)
    cloud(L, 68, 78, 34, P, 5, 3)
    cloud(L, 130, 62, 36, P, 9, 3)
    hill(L, [(0, 158), (40, 141), (72, 154), (112, 131), (150, 152)], P["hills"][0], 158, 2.6, 20, 3)
    hill(L, [(0, 162), (36, 166), (88, 156), (124, 164), (150, 158)], P["hills"][1], 171, 2.2, 18, 5)
    hill(L, [(0, 182), (52, 177), (104, 180), (150, 167)], P["hills"][2], None, 1.8, 16, 8, trees=(26, 1.8, 3.8))
    lake(L, 188, P, 2, 26)
    glade(L, 101, 192, 230, 9, 15, P, 5)
    ripples(L, 194, 236, 13, P["water"][1], 3)
    ripples(L, 192, 236, 9, P["water"][2], 8)
    T = Layer()
    limb(T, [(4, 250), (15, 212), (11, 170), (19, 130), (11, 84), (17, 38), (8, -8)], 11.0, 5.4, P, 2)
    limb(T, [(10, 222), (24, 228), (38, 238)], 4.6, 1.2, P, 21)
    limb(T, [(18, 134), (34, 118), (52, 114), (67, 106)], 3.6, 1.0, P, 3)
    limb(T, [(14, 72), (34, 50), (62, 43), (92, 29), (119, 31)], 4.4, 1.0, P, 4)
    limb(T, [(15, 38), (38, 19), (62, 12)], 3.0, 1.0, P, 6)
    twig(T, [(60, 44), (74, 55), (89, 57)], P, 2)
    twig(T, [(88, 30), (98, 20), (110, 13)], P)
    twig(T, [(48, 114), (54, 124), (53, 133)], P)
    top = mound(T, [(0, 219), (34, 224), (68, 235), (96, 244), (150, 250)], P, 4)
    tufts(T, top, P, 15, 5, 0, 84)
    L.over(T)
    for x, y, R, n, s in ((119, 31, 7.4, 4, 1), (93, 28, 6.4, 3, 12), (90, 58, 6.4, 3, 3), (63, 42, 7.0, 4, 4), (64, 11, 7.4, 4, 5), (38, 19, 5.6, 3, 6), (69, 105, 7.2, 4, 17), (50, 114, 5.4, 2, 8), (32, 52, 5.4, 3, 9), (53, 134, 5.0, 2, 10), (112, 11, 5.2, 2, 13)):
        posy(L, x, y, R, n, s, P)
    tiny(L, [(80, 34, 2.7, 0), (76, 56, 2.7, 1), (49, 46, 2.7, 0), (106, 29, 2.7, 1), (24, 128, 2.3, 1), (30, 224, 2.7, 0), (46, 229, 2.3, 1), (16, 221, 2.3, 0), (60, 235, 2.7, 1)])
    drift(L, 15, 7, lambda x, y: x < 30 or (y < 70 and x < 128))
    return L


def sword(P=ROSE):
    L = Layer()
    steps(L, (64, 128), P["sky"], 5, 40, 13)
    moon_on(L, 105.5, 94.5, 30, P, (4, 9), seed=5)
    cloud(L, 126, 110, 54, P, 3, 4)
    cloud(L, 76, 80, 38, P, 8, 3)
    cloud(L, 22, 30, 34, P, 11, 3)
    hill(L, [(0, 158), (34, 170), (72, 152), (112, 172), (150, 160)], P["hills"][0], 173, 2.6, 20, 3)
    hill(L, [(0, 176), (46, 184), (98, 174), (150, 183)], P["hills"][1], 187, 2.2, 18, 5)
    hill(L, [(0, 196), (60, 200), (112, 192), (150, 196)], P["hills"][2], 207, 1.8, 16, 7, trees=(24, 1.8, 3.8))
    b = P["bark"]
    x, top, hy, end = 32, 46, 94, 212
    steel = ("#ffffff", "#f6eded", "#dccbd2", "#b7a0b0", "#8d768c", b[2])
    for y in range(hy + 3, end):
        wave = 2.6 + 0.9 * math.sin(y * 0.42) + 0.5 * math.sin(y * 0.93 + 1)
        L.px(x, y, P["hills"][3][0])
        for i in range(1, 9):
            c = steel[0] if i == 1 else steel[1] if i <= wave else steel[2] if i <= wave + 1.4 else steel[3] if i < 7 else steel[4]
            L.px(x + i, y, c)
        g = (y * 1.0 + 3) % 52
        for i in range(2, 7):
            if abs(g - (12 - i)) < 1.6:
                L.px(x + i, y, steel[0])
        L.px(x + 9, y, steel[5])
    L.put(rect(x - 1, hy + 3, x + 11, hy + 10), GOLD[1])
    L.put(rect(x - 1, hy + 3, x + 2, hy + 10), GOLD[0])
    L.put(rect(x + 7, hy + 3, x + 11, hy + 10), GOLD[2])
    for y in range(top, hy):
        k = (y - top - 1) % 9
        for i in range(11):
            d = abs(i - 5) + abs(k - 4) * 1.15
            base = PINK[3] if i < 3 else PINK[4] if i < 9 else PINK[5]
            c = PINK[0] if d <= 2.4 and i <= 5 else PINK[1] if d <= 2.6 else PINK[5] if d <= 4.0 and k > 4 else base
            L.px(x - 1 + i, y, c)
        L.px(x - 2, y, b[0])
        L.px(x + 10, y, b[0])
    L.put(rect(x - 2, top - 5, x + 11, top + 1), b[0])
    L.put(rect(x - 1, top - 4, x + 10, top), GOLD[1])
    L.put(rect(x - 1, top - 4, x + 4, top - 2), GOLD[0])
    L.put(rect(x + 7, top - 4, x + 10, top), GOLD[2])
    L.put(rect(x - 9, hy - 2, x + 18, hy + 4), b[0])
    L.put(rect(x - 10, hy - 1, x + 19, hy + 3), b[0])
    L.put(rect(x - 9, hy - 1, x + 18, hy + 3), GOLD[1])
    L.put(rect(x - 9, hy - 1, x + 9, hy), GOLD[0])
    L.put(rect(x - 6, hy + 2, x + 18, hy + 3), GOLD[2])
    for pts, c in (([(14, 2), (23, 7), (27, 18), (25, 27)], PINK[4]), ([(14, 2), (21, 9), (24, 19), (24, 27)], PINK[3])):
        for px_, py_ in thin(catmull([(x + q, hy + w) for q, w in pts], 120)):
            L.px(px_, py_, c)
    for dx, h in ((-2, 13), (0, 15), (2, 12)):
        L.put(rect(x + 24 + dx, hy + 32, x + 25 + dx, hy + 32 + h), PINK[3] if dx else PINK[2])
    sakura(L, x + 24.5, hy + 30.5, 6.6, -math.pi / 2)
    T = Layer()
    t = mound(T, [(0, 209), (36, 204), (66, 211), (98, 226), (128, 237), (150, 243)], P, 6)
    tufts(T, t, P, 22, 3, 0, 128, 4, 10)
    L.over(T)
    for px_, py_, R, rot, d in ((7, 219, 5.0, 0.4, 1), (23, 215, 4.8, 1.0, 1), (15, 215, 6.6, 0.2, 0), (57, 212, 4.8, 0.7, 1), (76, 222, 5.0, 0.1, 1), (67, 216, 6.6, 0.9, 0)):
        sakura(L, px_, py_, R, rot, d)
    tiny(L, [(36, 213, 2.3, 1), (44, 222, 2.7, 0), (28, 229, 2.7, 1), (62, 230, 2.3, 1), (92, 231, 2.7, 0), (108, 236, 2.3, 1), (12, 232, 2.3, 0)])
    T = Layer()
    limb(T, [(158, 52), (136, 38), (114, 37), (96, 23), (80, 20)], 4.4, 1.0, P, 7)
    limb(T, [(146, 44), (136, 20), (118, 8)], 2.8, 0.9, P, 9)
    twig(T, [(122, 38), (130, 52), (128, 68)], P, 2)
    L.over(T)
    for px_, py_, R, n, s in ((78, 20, 6.8, 4, 31), (97, 24, 6.4, 3, 32), (128, 70, 6.8, 4, 33), (116, 37, 6.6, 4, 34), (116, 7, 7.2, 4, 35), (138, 22, 6.4, 3, 36), (142, 43, 5.6, 3, 37)):
        posy(L, px_, py_, R, n, s, P)
    tiny(L, [(106, 30, 2.7, 0), (128, 37, 2.7, 1), (130, 56, 2.3, 1), (127, 13, 2.7, 0)])
    drift(L, 15, 27, lambda x, y: (y < 86 and x > 64) or (18 < x < 64 and y > 36))
    return L


def shrine(L, cx, base, w, h, tones=RED, rope=True):
    hi, li, mi, dk = tones[:4]
    top = base - h
    for sg in (-1, 1):
        for y in range(int(top + h * 0.12), int(base)):
            f = (y - top) / h
            c = cx + sg * (w / 2 - 1.6 + 1.6 * f)
            hw = 3.0
            for i in range(-3, 4):
                L.px(math.floor(c) + i, y, hi if i == -3 else li if i < 0 else mi if i < 2 else dk)
        c = cx + sg * w / 2
        L.put(rect(math.floor(c) - 4, base - 9, math.floor(c) + 5, base), tones[4])
        L.put(rect(math.floor(c) - 4, base - 9, math.floor(c) - 2, base), "#40334a")
    y2 = round(base - h * 0.70)
    L.put(rect(cx - w / 2 - 7, y2, cx + w / 2 + 7, y2 + 5), li)
    L.put(rect(cx - w / 2 - 7, y2, cx + w / 2 + 7, y2 + 1), hi)
    L.put(rect(cx - w / 2 - 7, y2 + 3, cx + w / 2 + 7, y2 + 5), dk)
    L.put(rect(cx - 3, top + 6, cx + 3, y2), mi)
    L.put(rect(cx - 3, top + 6, cx - 2, y2), li)
    L.put(rect(cx + 2, top + 6, cx + 3, y2), dk)
    half = w / 2 + 11
    for x in range(int(cx - half), int(cx + half)):
        q = abs(x + 0.5 - cx) / half
        up = int(round(5 * q**2.5))
        y = top - up
        L.put(rect(x, y - 1, x + 1, y + 3), tones[4])
        L.put(rect(x, y - 1, x + 1, y), "#4a3b54")
        L.put(rect(x, y + 3, x + 1, y + 4), hi)
        L.put(rect(x, y + 4, x + 1, y + 7), li)
        L.put(rect(x, y + 7, x + 1, y + 9), dk)
    if rope:
        for x in range(int(cx - w * 0.42), int(cx + w * 0.42)):
            f = (x + 0.5 - cx) / (w * 0.42)
            y = int(round(y2 + 6 + (1 - f * f) * 6))
            L.px(x, y, "#f0e2d2" if (x // 2) % 2 else "#cdb5a4")
            L.px(x, y + 1, "#cdb5a4" if (x // 2) % 2 else "#a48c86")
        for f in (-0.52, 0.0, 0.52):
            x, y = int(round(cx + f * w * 0.42)), int(round(y2 + 8 + (1 - f * f) * 6))
            for j, dx in enumerate((-1, 1, -1)):
                L.put(rect(x + dx - 1, y + j * 3, x + dx + 2, y + j * 3 + 3), "#fbf0ea" if j % 2 == 0 else "#e6d3d3")


def gate(P=DUSK):
    L = Layer()
    steps(L, (60, 120), P["sky"], 5, 40, 23)
    moon_on(L, 42.5, 84.5, 29, P, (4, 9), seed=9)
    cloud(L, 24, 101, 50, P, 4, 4)
    cloud(L, 116, 58, 46, P, 6, 4)
    cloud(L, 86, 84, 30, P, 7, 3)
    hill(L, [(0, 150), (30, 160), (66, 146), (108, 164), (150, 142)], P["hills"][0], 165, 2.6, 20, 13)
    hill(L, [(0, 164), (40, 173), (100, 170), (150, 162)], P["hills"][1], 176, 2.0, 18, 15, trees=(26, 1.8, 3.6))
    lake(L, 182, P, 4, 26)
    glade(L, 42, 186, 232, 9, 15, P, 6)
    ripples(L, 188, 236, 15, P["water"][1], 13)
    ripples(L, 186, 236, 10, P["water"][2], 18)
    cx = 103
    for y in range(203, 230):
        o = int(round(math.sin(y * 0.9) * (1 + (y - 203) * 0.06)))
        if (y - 203) % 5 == 4 or (y > 218 and y % 2):
            continue
        for sg in (-1, 1):
            c = cx + sg * 25 + o
            L.put(rect(c - 3, y, c + 4, y + 1), mix(RED[2], P["water"][0], 0.30 + (y - 203) / 27 * 0.45))
    shrine(L, cx, 202, 50, 82)
    for sg in (-1, 1):
        c = cx + sg * 25
        L.put(rect(c - 8, 202, c + 9, 203), P["water"][1])
        L.put(rect(c - 5, 204, c + 12, 205), P["water"][1])
    T = Layer()
    limb(T, [(-8, 58), (14, 43), (38, 40), (58, 25), (80, 23)], 5.0, 1.0, P, 7)
    limb(T, [(4, 50), (16, 24), (32, 8)], 3.2, 1.0, P, 9)
    twig(T, [(26, 42), (18, 56), (19, 70)], P, 2)
    twig(T, [(58, 26), (66, 14), (78, 9)], P)
    L.over(T)
    for x, y, R, n, s in ((82, 23, 7.0, 4, 41), (58, 26, 6.4, 3, 42), (19, 72, 6.8, 4, 43), (37, 41, 6.8, 4, 44), (34, 7, 7.4, 4, 45), (13, 28, 6.8, 4, 46), (11, 47, 5.6, 3, 47), (80, 7, 5.2, 2, 48)):
        posy(L, x, y, R, n, s, P)
    tiny(L, [(70, 24, 2.7, 0), (48, 33, 2.7, 1), (18, 58, 2.3, 1), (24, 16, 2.7, 0), (24, 43, 2.7, 0)])
    drift(L, 16, 47, lambda x, y: (x < 94 and y < 90) or (x > 62 and 104 < y < 206))
    return L


def cat(L, cx, base, P, fur=None, cheek=PINK[4], flower=True):
    f = fur or (P["bark"][0], P["bark"][1], P["bark"][2], P["bark"][3])
    A = Layer()
    A.put(disc(cx, base - 12, 12.5, 14), f[1])
    A.put(disc(cx, base - 6, 15, 7.5), f[1])
    for sg in (-1, 1):
        A.put(poly([(cx + sg * 17.2, base - 34), (cx + sg * 15.0, base - 50.5), (cx + sg * 13.2, base - 51), (cx + sg * 4.0, base - 42)]), f[1])
    A.put(disc(cx, base - 32, 18.5, 12.8), f[1])
    m = A.on.copy()
    lit = m & ~(np.roll(np.roll(m, 1, 0), 1, 1))
    A.put(lit, f[3])
    lit2 = m & ~(np.roll(np.roll(m, 2, 0), 2, 1)) & ~lit
    A.put(lit2, f[2])
    A.put(m & ~np.roll(m, -1, 1), f[0])
    for sg in (-1, 1):
        A.put(poly([(cx + sg * 14.8, base - 39), (cx + sg * 13.6, base - 46.5), (cx + sg * 8.0, base - 41.5)]), PINK[3])
        A.put(poly([(cx + sg * 13.6, base - 39), (cx + sg * 12.9, base - 43.6), (cx + sg * 9.6, base - 40.6)]), PINK[2])
        A.put(disc(cx + sg * 5.2, base - 1.8, 4.0, 2.6), f[2])
        A.put(disc(cx + sg * 5.2, base - 1.4, 3.4, 2.0), f[1])
        for q in (-1, 1):
            A.put(rect(math.floor(cx + sg * 5.2) + q, base - 2, math.floor(cx + sg * 5.2) + q + 1, base), f[3])
    A.put(rect(cx - 10.5, base - 21, cx + 10.5, base - 18), RED[1])
    A.put(rect(cx - 10.5, base - 21, cx + 10.5, base - 20), RED[0])
    A.put(rect(cx - 9.5, base - 18, cx + 9.5, base - 17), RED[3])
    A.put(disc(cx, base - 16.0, 2.9), GOLD[1])
    A.put(disc(cx - 0.6, base - 16.8, 1.5), GOLD[0])
    A.put(rect(cx - 0.5, base - 15.5, cx + 0.5, base - 13), GOLD[2])
    e = PINK[0]
    fl = math.floor
    for sg in (-1, 1):
        ex = cx + sg * 8.5
        for dx, dy in ((-3, 1), (-2, 0), (-1, -1), (0, -1), (1, -1), (2, 0), (3, 1), (-3, 2), (3, 2)):
            A.px(fl(ex) + dx, base - 33 + dy, e)
        A.put(disc(cx + sg * 12.5, base - 27.2, 2.9, 1.7), cheek)
        for k in (0, 1):
            for i in range(5):
                A.px(fl(cx + sg * (16.5 + i)), base - 30 + k * 4 + (i * (1 if k else -1)) // 3, f[3])
    c = fl(cx)
    for dx, dy in ((-1, 0), (0, 0), (1, 0), (0, 1)):
        A.px(c + dx, base - 29 + dy, PINK[3])
    for dx, dy in ((-4, 2), (-3, 3), (-2, 3), (-1, 2), (0, 2), (1, 2), (2, 3), (3, 3), (4, 2)):
        A.px(c + dx, base - 29 + dy, e)
    ring = np.zeros_like(m)
    for dx, dy in ((1, 0), (-1, 0), (0, 1)):
        ring |= np.roll(np.roll(m, dx, 1), dy, 0)
    L.put(ring & ~m & (YY > base - 9), f[3])
    L.over(A)
    if flower:
        sakura(L, cx + 10.5, base - 42.5, 5.6, -math.pi / 2)


def tail(L, pts, P, r=2.8):
    f = P["bark"]
    p = catmull(pts, 200)
    m = np.zeros((H, W), bool)
    for x, y in p:
        m |= disc(x, y, r)
    L.put(m, f[1])
    L.put(m & ~np.roll(np.roll(m, 1, 0), 1, 1), f[3])


def kitty(P=DUSK):
    L = Layer()
    steps(L, (56, 116), P["sky"], 5, 40, 33)
    moon_on(L, 48.5, 98.5, 36, P, (5, 11), seed=8)
    cloud(L, 22, 82, 48, P, 14, 4)
    cloud(L, 42, 127, 46, P, 15, 4)
    cloud(L, 30, 34, 38, P, 16, 3)
    hill(L, [(0, 198), (40, 186), (80, 201), (120, 184), (150, 193)], P["hills"][0], 204, 2.6, 20, 3)
    hill(L, [(0, 208), (44, 215), (96, 206), (150, 217)], P["hills"][1], 219, 2.0, 18, 5)
    hill(L, [(0, 229), (60, 224), (120, 231), (150, 224)], P["hills"][2], None, 1.8, 16, 7, trees=(26, 1.8, 3.8))
    T = Layer()
    limb(T, [(162, 192), (134, 178), (104, 173), (70, 176), (40, 168), (20, 170)], 8.4, 1.1, P, 3)
    twig(T, [(58, 175), (44, 185), (34, 186)], P, 2)
    limb(T, [(160, 58), (134, 38), (108, 34), (88, 18)], 5.2, 1.0, P, 5)
    limb(T, [(146, 46), (134, 20), (130, 4)], 2.8, 1.0, P, 8)
    twig(T, [(120, 36), (112, 50), (113, 62)], P, 2)
    L.over(T)
    tail(L, [(94, 168), (82, 174), (78, 188), (81, 200), (73, 209), (64, 205), (64, 199)], P)
    cat(L, 106.5, 173, P)
    for x, y, R, n, s in ((21, 169, 7.0, 4, 51), (34, 187, 6.2, 3, 52), (47, 170, 5.6, 3, 53), (138, 181, 6.0, 3, 54), (87, 17, 7.2, 4, 55), (113, 64, 6.4, 3, 56), (110, 34, 6.8, 4, 57), (135, 36, 7.0, 4, 58), (130, 8, 7.0, 4, 59)):
        posy(L, x, y, R, n, s, P)
    tiny(L, [(99, 26, 2.7, 0), (112, 51, 2.3, 1), (123, 36, 2.7, 0), (145, 52, 2.7, 1), (33, 168, 2.3, 0), (68, 177, 2.3, 0)])
    drift(L, 15, 57, lambda x, y: (x > 74 and y < 84) or (x > 60 and 112 < y < 214))
    return L


def night(P=NIGHT):
    L = Layer()
    steps(L, (74, 146), P["sky"], 5, 40, 43)
    L.put(cdisc(40.5, 63.5, 34), P["halo"][1])
    L.put(cdisc(40.5, 63.5, 29), P["halo"][0])
    m = tidy(cdisc(40.5, 63.5, 24.5) & ~cdisc(51.5, 55.5, 21.7), 3)
    L.put(m, P["moon"][0])
    L.put(m & ~disc(39.0, 61.8, 24.5), P["moon"][1])
    rng = np.random.default_rng(5)
    for _ in range(26):
        x, y = rng.integers(4, 146), rng.integers(4, 178)
        if (x - 40) ** 2 + (y - 63) ** 2 > 36**2:
            L.px(x, y, P["cloud"][1] if rng.random() < 0.6 else PINK[2])
    for x, y in ((18, 24), (76, 40), (22, 150), (86, 176)):
        for d in range(-2, 3):
            L.px(x + d, y, PINK[2] if abs(d) < 2 else P["cloud"][1])
            L.px(x, y + d, PINK[2] if abs(d) < 2 else P["cloud"][1])
        L.px(x, y, PINK[0])
    cloud(L, 26, 98, 50, P, 14, 4)
    cloud(L, 112, 160, 52, P, 15, 4)
    hill(L, [(0, 212), (36, 199), (80, 216), (118, 200), (150, 211)], P["hills"][0], 217, 2.6, 20, 3)
    hill(L, [(0, 226), (52, 231), (100, 221), (150, 228)], P["hills"][2], None, 1.8, 16, 5, trees=(28, 1.8, 4.0))
    T = Layer()
    limb(T, [(162, 22), (138, 46), (122, 80), (98, 96), (82, 122), (56, 134)], 6.4, 1.2, P, 3)
    limb(T, [(122, 80), (131, 108), (124, 134), (129, 158)], 3.0, 1.0, P, 4)
    limb(T, [(144, 40), (120, 25), (99, 26)], 2.8, 1.0, P, 5)
    twig(T, [(92, 106), (100, 122), (97, 137)], P, 2)
    L.over(T)
    for x, y, R, n, s in ((134, 54, 11, 3, 61), (100, 95, 10, 3, 62), (55, 135, 9.5, 3, 63), (128, 161, 10, 3, 64), (117, 24, 9, 3, 65), (80, 121, 8, 2, 66), (129, 113, 8.5, 2, 67), (146, 14, 9, 3, 68), (97, 139, 7, 2, 69)):
        posy(L, x, y, R, n, s, P, 2, 1)
    tiny(L, [(102, 26, 2.7, 0), (114, 88, 2.7, 1), (69, 129, 2.7, 0), (126, 135, 2.7, 0)])
    drift(L, 14, 67, lambda x, y: (x > 74 and y < 176) or (x < 76 and 28 < y < 100) or (38 < x < 76 and y < 150))
    return L


SCENES = {"tree": tree, "sword": sword, "gate": gate, "kitty": kitty, "night": night}


if __name__ == "__main__":
    out = sys.argv[1]
    for i, (name, scene) in enumerate(SCENES.items(), 1):
        art = scene()
        save(art, f"{out}/{i}-{name}.png", 1)
        save(art, f"{out}/{i}-{name}-4k.png", 16)
