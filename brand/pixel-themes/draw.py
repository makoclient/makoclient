import math
import sys

import cv2
import numpy as np

KIND = sys.argv[1]
W, H = (480, 270) if KIND == "wallpaper" else (150, 240)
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


SAKURA = ["#ffffff", "#fff0f4", "#ffd9e5", "#ffbdd2", "#ff9bbd", "#f4749f", "#d44f86", "#a53773", "#742a5f"]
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


def streak(layer, cx, cy, w, h, color, seed=0, edge=None, mask=None):
    n = noise1(W, 16, seed, 3)
    half = h * np.clip(1 - ((np.arange(W) + 0.5 - cx) / w) ** 2, 0, 1) ** 0.6
    top = cy - half * (0.7 + 0.5 * n)
    bot = cy + half * 0.55 * (0.8 + 0.4 * noise1(W, 11, seed + 9, 2))
    m = (YY + 0.5 >= top[None]) & (YY + 0.5 <= bot[None]) & (half[None] > 0.35)
    if mask is not None:
        m &= mask
    layer.put(m, color)
    if edge:
        up = m & ~np.roll(m, 1, 0)
        layer.put(up, edge)
    return m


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


def tone(t, table=SAKURA):
    return table[int(np.clip(round(t), 0, len(table) - 1))]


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


PINK = ("#fff5f7", "#ffdbe6", "#ffb7ce", "#ff8db1", "#de5f8e", "#a23a69")
GOLD = ("#f5e0b4", "#e0bb84", "#a97d5e")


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


def tail(L, pts, P, r=2.8):
    f = P["bark"]
    p = catmull(pts, 200)
    m = np.zeros((H, W), bool)
    for x, y in p:
        m |= disc(x, y, r)
    L.put(m, f[1])
    L.put(m & ~np.roll(np.roll(m, 1, 0), 1, 1), f[3])


def fill(L, pts, color, thr=0.5):
    p = np.asarray(pts, float)
    x0, y0 = (np.floor(p.min(0)) - 1).astype(int)
    x1, y1 = (np.ceil(p.max(0)) + 2).astype(int)
    a, b, c, d = max(0, x0), max(0, y0), min(W, x1), min(H, y1)
    full = np.zeros((H, W), bool)
    if c <= a or d <= b:
        return full
    im = np.zeros(((y1 - y0) * SS, (x1 - x0) * SS), np.uint8)
    cv2.fillPoly(im, [np.round((p - (x0, y0)) * SS).astype(np.int32)], 255)
    m = cv2.resize(im, (int(x1 - x0), int(y1 - y0)), interpolation=cv2.INTER_AREA) >= 255 * thr
    full[b:d, a:c] = m[b - y0 : d - y0, a - x0 : c - x0]
    if color is not None:
        L.put(full, color)
    return full


def spot(L, x, y, r, ry, color, below=H):
    a, b, c, d = max(0, int(x - r - 1)), max(0, int(y - ry - 1)), min(W, int(x + r + 2)), min(H, below, int(y + ry + 2))
    if c <= a or d <= b:
        return
    m = ((XX[b:d, a:c] + 0.5 - x) / max(r, 0.5)) ** 2 + ((YY[b:d, a:c] + 0.5 - y) / max(ry, 0.5)) ** 2 <= 1
    L.rgb[b:d, a:c][m] = C(color)
    L.on[b:d, a:c] |= m


def bar(L, x0, x1, y, color):
    if 0 <= y < H and x1 > x0:
        a, b = max(0, int(x0)), min(W, int(x1))
        L.rgb[int(y), a:b] = C(color)
        L.on[int(y), a:b] = True


def stroke(L, pts, color, n=160):
    for x, y in thin(catmull(pts, n)):
        L.px(x, y, color)


def big(m, least):
    n, lab, st, _ = cv2.connectedComponentsWithStats(m.astype(np.uint8), connectivity=8)
    return (st[:, cv2.CC_STAT_AREA] >= least)[lab] & m


def crag(L, px, py, sl, sr, tones, seed=0, bottom=H, jag=3.0, freq=3.6, light=0.60, snow=None, rocks=0.55, streak=None, wob=0.05, smooth=5, cap=0.0, least=1, slim=2.2):
    x = np.arange(W) + 0.5
    d = x - px
    n = noise1(W, 20, seed, 4, 0.6)
    n = (n - n[int(np.clip(px, 0, W - 1))]) * jag * np.clip(np.abs(d) / 14, 0, 1)
    top = np.round(py + np.where(d < 0, -d * sl, d * sr) + n)
    m = (YY >= top[None]) & (YY < bottom)
    dy = np.maximum(YY + 0.5 - py, 0) + 12
    a = np.clip((XX + 0.5 - px) / dy + noise2(34, seed + 1, 2, 0.4, 0.8, 1.4) * wob, -3.9, 3.9)
    rng = np.random.default_rng(seed + 2)
    e = np.cumsum(np.concatenate([[-4.2], rng.uniform(0.55, 1.7, int(9 * freq * 1.3)) / freq]))
    i = np.clip(np.searchsorted(e, a), 1, len(e) - 1)
    ph = (a - e[i - 1]) / (e[i] - e[i - 1])
    lf = np.where(a < 0, light, 1 - light) + noise2(26, seed + 3, 2, 0.4, 0.7, 1.8) * 0.12
    k = cv2.medianBlur(np.where(ph < lf - 0.20, 0, np.where(ph < lf, 1, 2)).astype(np.uint8), smooth)
    table = np.stack([C(c) for c in tones])
    deep = YY - top[None]
    if snow:
        L.put(m, np.stack([C(c) for c in snow])[k])
        q = noise2(9, seed + 5, 2, 0.5, 0.5, 2.6)
        r = cv2.medianBlur(((ph > lf - 0.05) & (ph < lf + 0.30) & (q > 1.35 - rocks) & (deep > 3)).astype(np.uint8), 3) > 0
        L.put(m & big(tidy(r, 2), least), table[k])
    else:
        L.put(m, table[k])
        if streak:
            q = noise2(12, seed + 5, 2, 0.5, 0.5, 3.0)
            g = np.abs(ph - lf - 0.06) < np.minimum(0.12 * np.clip(q - 0.9 + streak[1], 0, 1.2), slim / ((e[i] - e[i - 1]) * dy))
            if cap:
                g |= deep < cap + noise1(W, 5, seed + 9, 2)[None] * cap * 0.7
            r = cv2.medianBlur((g & (deep > 1)).astype(np.uint8), 3) > 0
            L.put(m & big(tidy(r, 2), least), streak[0])
    return top


def veil(L, y0, y1, color, n=4, seed=0, amp=3.0, cell=46, mask=None, last=1.0):
    src, c = L.rgb.copy(), C(color).astype(float)
    for i in range(n):
        y = y0 + (y1 - y0) * i / max(n - 1, 1)
        m = YY >= np.round(y + noise1(W, cell, seed + i, 3) * amp)[None]
        if mask is not None:
            m &= mask
        k = last * (i + 1) / n
        L.rgb[m] = (src[m] * (1 - k) + c * k).round().astype(np.uint8)


def boulder(L, x, y, w, h, tones, seed=0, cap=None, depth=3.0, cracks=2, sink=8):
    rng = np.random.default_rng(seed)
    n = 13
    t = np.linspace(math.pi, 2 * math.pi, n) + rng.uniform(-0.07, 0.07, n)
    q = rng.uniform(0.86, 1.06, n)
    lean = rng.uniform(-0.16, 0.16)
    p = [(x + (math.copysign(abs(math.cos(a)) ** 0.82, math.cos(a)) + lean * abs(math.sin(a))) * w / 2 * b, y - abs(math.sin(a)) ** 0.80 * h * b) for a, b in zip(t, q)]
    m = fill(L, p + [(x + w * 0.52, y + sink), (x - w * 0.52, y + sink)], tones[1])
    k = [(x + w * u, y - h * v) for u, v in ((-0.40, 0.30), (-0.22, 0.58), (-0.02, 0.50), (0.16, 0.66), (0.33, 0.46))]
    k = [(a + rng.uniform(-0.04, 0.04) * w, b + rng.uniform(-0.06, 0.06) * h) for a, b in k]
    L.put(fill(L, p[1:10] + k[::-1], None) & m, tones[2])
    L.put(fill(L, [p[9], p[10], p[11], p[12], (x + w * 0.52, y + sink), (x + w * 0.20, y + sink), (x + w * 0.14, y - h * 0.18), k[3], k[4]], None) & m, tones[0])
    L.put(fill(L, [k[1], k[2], (x - w * 0.02, y - h * 0.12), (x - w * 0.10, y + sink), (x - w * 0.24, y + sink)], None) & m, mix(tones[1], tones[2], 0.45))
    e = m & ~np.roll(m, 1, 0) & (XX < x + w * 0.22)
    L.put(e & (noise1(W, 9, seed + 1, 2)[None] > -0.5), tones[3])
    for _ in range(cracks):
        a = k[int(rng.integers(1, 4))]
        b = (a[0] + rng.uniform(-5, 5), a[1] + h * rng.uniform(0.25, 0.5))
        for u, v in thin(catmull([a, ((a[0] + b[0]) / 2 + rng.uniform(-2.5, 2.5), (a[1] + b[1]) / 2), b], 60)):
            if 0 <= u < W and 0 <= v < H and m[v, u]:
                L.px(u, v, tones[0])
    if cap:
        tp = np.where(m.any(0), m.argmax(0), H)
        dd = depth + noise1(W, 8, seed + 4, 3) * depth * 0.5
        c = m & (YY < (tp + dd)[None])
        up = np.zeros_like(m)
        for o in (1, 2):
            up |= np.roll(m, -o, 0) & ~m
        L.put(up & (noise1(W, 12, seed + 6, 2)[None] > -0.6), cap[0])
        L.put(c, cap[0])
        L.put(c & (YY >= (tp + dd - 1.6)[None]), cap[1])
    return m


BELL = ["  a  ", " aab ", " abb ", " abbc", "aabbc", "aabcc", "a b c"]
VIOLET = ("#c6cbee", "#a2a8dc", "#7b81bf", "#565b94", "#3a3e69")
WHITE = ("#ffffff", "#f2f4f6", "#dce3e9", "#b6c1cd", "#8896a5", "#5a6776")


def bluebell(L, x, y, h, lean, seed=0, stem="#54705f", pal=VIOLET, n=3):
    rng = np.random.default_rng(seed)
    p = catmull([(x, y), (x + lean * 0.25, y - h * 0.55), (x + lean * 0.7, y - h * 0.95), (x + lean * 1.25, y - h * 0.90)], 120)
    for a, b in thin(p):
        L.px(a, b, stem)
    for i in range(n):
        a, b = p[int(len(p) * (0.99 - i * 0.19))]
        s = 1 if (i % 2 == 0) == (lean > 0) else -1
        ox = s * (2 if i else 1)
        L.px(a + ox * 0.5, b + 1, stem)
        t = int(i > 0 and rng.random() < 0.7)
        stamp(L, BELL, a + ox, b + 5.5, {"a": pal[t], "b": pal[t + 1], "c": pal[t + 2]})


def blade(L, x, y, h, lean, color):
    for a, b in thin(catmull([(x, y), (x + lean * 0.3, y - h * 0.6), (x + lean, y - h)], 40)):
        L.px(a, b, color)


def grass(L, x, y, w, n, h, colors, seed=0):
    rng = np.random.default_rng(seed)
    for _ in range(n):
        q = rng.uniform(-0.5, 0.5)
        blade(L, x + q * w, y, h * rng.uniform(0.55, 1.05), q * 9 + rng.uniform(-3, 3), colors[int(rng.integers(len(colors)))])


LEAF = [["  aa", " aab", "aabb", "bbb "], ["aa  ", "baa ", "bbaa", " bbb"], ["aab ", "aabb", " bbb"], [" aab", "aabb", "bbb "], ["aaab", "abbb"], [" a ", "aab", "abb", " b "]]


def leafy(L, ctrl, greens, bark, n, seed=0, spread=5.0):
    rng = np.random.default_rng(seed)
    p = catmull(ctrl, 240)
    for a, b in thin(p):
        L.px(a, b, bark)
    todo = []
    for i in range(n):
        a, b = p[int(rng.uniform(0.10, 0.999) * 239)]
        t = int(rng.integers(0, len(greens) - 1))
        todo.append((t, a + rng.normal() * spread, b + rng.normal() * spread * 0.62))
    for t, a, b in sorted(todo, key=lambda q: -q[0]):
        stamp(L, LEAF[int(rng.integers(len(LEAF)))], a, b, {"a": greens[t], "b": greens[t + 1]})


MAPLE = ("#f2c48d", "#e3a067", "#cf774f", "#b05343", "#833a3c", "#572a33")
LOBES = [(0, 1.0), (13, 0.60), (27, 0.44), (44, 0.74), (54, 0.94), (64, 0.66), (82, 0.38), (104, 0.62), (114, 0.68), (128, 0.42), (160, 0.26), (180, 0.20)]


def maple(L, x, y, R, rot, t=1, pal=MAPLE, stem=True):
    ca, sa = math.cos(rot), math.sin(rot)

    def at(deg, r, s):
        u, v = math.cos(math.radians(deg)) * r * R, math.sin(math.radians(deg)) * r * R * s
        return x + u * ca - v * sa, y + u * sa + v * ca

    last = len(pal) - 1
    half = {s: [at(d, r, s) for d, r in LOBES] for s in (1, -1)}
    lit = 1 if (-sa * -0.6 + ca * -0.8) > 0 else -1
    if stem:
        ex, ey = x - ca * R * 0.95 + sa * R * 0.12, y - sa * R * 0.95 - ca * R * 0.12
        line(L, (x - ca * R * 0.15, y - sa * R * 0.15), (ex, ey), pal[last])
    fill(L, half[-lit] + half[lit][::-1], pal[min(last, t + 1)], 0.42)
    fill(L, half[lit], pal[t], 0.50)
    if R >= 5.5:
        for d, r in ((0, 0.78), (54, 0.66), (-54, 0.66)):
            line(L, (x - ca * R * 0.1, y - sa * R * 0.1), at(abs(d), r, 1 if d >= 0 else -1), pal[min(last, t + 2)])


def spray(L, x, y, R, n, seed, pal=MAPLE, warm=0.0, fan=1.25):
    rng = np.random.default_rng(seed)
    todo = []
    for i in range(n):
        a = math.pi / 2 + (i - (n - 1) / 2) * (2 * fan / max(n - 1, 1)) + rng.uniform(-0.2, 0.2)
        q = R * rng.uniform(0.75, 1.15)
        r = R * rng.uniform(0.70, 1.0)
        front = i % 2 == 0
        t = int(np.clip(round(rng.uniform(0.6, 2.4) - warm + (0 if front else 1.2)), 0, 4))
        todo.append((front, x + math.cos(a) * q, y + math.sin(a) * q * 0.85, r, a, t))
    for front, px_, py_, r, a, t in sorted(todo, key=lambda k: k[0]):
        maple(L, px_, py_, r, a, t, pal)


def frond(L, x, y, ang, ln, tones, bend=0.6, wide=0.26, seed=0):
    n = int(ln * 2)
    p = [(x, y)]
    a = ang
    for i in range(n):
        a += bend / n
        p.append((p[-1][0] + math.cos(a) * 0.5, p[-1][1] + math.sin(a) * 0.5))
    for i in range(6, n - 1, 6):
        f = i / n
        q = ln * wide * min(1.0, 0.45 + f * 2.2) * (1 - f) ** 0.75 + 1.2
        b = math.atan2(p[i][1] - p[i - 1][1], p[i][0] - p[i - 1][0])
        for s in (-1, 1):
            e = b + s * 0.92
            c = tones[0 if math.cos(e) * -0.6 + math.sin(e) * -0.8 > 0 else 1]
            line(L, p[i], (p[i][0] + math.cos(e) * q, p[i][1] + math.sin(e) * q), c)
            line(L, (p[i][0] + math.cos(b), p[i][1] + math.sin(b)), (p[i][0] + math.cos(b) + math.cos(e) * q * 0.6, p[i][1] + math.sin(b) + math.sin(e) * q * 0.6), c)
    for a_, b_ in thin(p):
        L.px(a_, b_, tones[2])


def conifer(L, x, base, h, tones, snow=None, seed=0, wide=0.38):
    rng = np.random.default_rng(seed)
    x = math.floor(x) + 0.5
    y, j = base - h, 0
    bar(L, math.floor(x), math.floor(x) + 1, y - 1, tones[0])
    while y < base:
        t = int(rng.integers(4, 7)) if h > 26 else int(rng.integers(3, 5))
        w = h * wide * 0.5 * ((y - base + h + t) / h) ** 0.85 + 1.0
        a, b = w * rng.uniform(0.85, 1.12), w * rng.uniform(0.85, 1.12)
        for i in range(t):
            if y + i >= base:
                break
            f = 0.42 + 0.58 * (i + 1) / t
            l, r = round(x - a * f), round(x + b * f)
            bar(L, l, max(r, l + 1), y + i, tones[0])
            if r - l > 4:
                bar(L, l, l + max(1, round((r - l) * 0.34)), y + i, tones[1])
            if snow and w > 1.6 and i < 2:
                if i == 0:
                    q, o = rng.uniform(0.40, 0.80), rng.uniform(0.0, 0.30)
                bar(L, l + round((r - l) * o), l + round((r - l) * min(1, o + q * (1 if i == 0 else 0.6))), y + i, snow[0] if i == 0 else snow[1])
        y += max(2, t - 1)
        j += 1
    bar(L, math.floor(x), math.floor(x) + 1, base, tones[0])


def bough(L, ctrl, tones, snow, size, seed=0, load=4.2):
    rng = np.random.default_rng(seed)
    n = 400
    p = catmull(ctrl, n)
    ln = np.linalg.norm(np.gradient(p, axis=0), axis=1).sum()
    way = -1 if p[-1, 0] < p[0, 0] else 1
    k = int(ln / 2.6)
    order = rng.permutation(k)
    for i in order:
        f = (i + 0.5) / k
        x, y = p[int(f * (n - 1))]
        l = size * (0.70 + 0.30 * math.sin(math.pi * min(1, f * 1.15 + 0.2))) * (1 - f) ** 0.24 * rng.uniform(0.50, 1.08) + 2.5
        lean = way * (0.30 + 0.75 * f**3) + rng.uniform(-0.12, 0.12)
        c = tones[int(rng.integers(0, 3))]
        for j in range(int(l)):
            w = 1.9 * (1 - j / l) ** 0.8 + 0.5
            u = x + lean * j
            bar(L, round(u - w), max(round(u + w), round(u - w) + 1), int(y + j), c)
            if j % 3 == 1 and j < l - 1:
                L.px(round(u - w) - 1, y + j + 1, c)
                L.px(round(u + w), y + j + 1, c)
    d = p[-1] - p[-12]
    d = math.atan2(d[1], d[0])
    for i in range(26):
        f = rng.uniform(0.80, 1.0)
        x, y = p[int(f * (n - 1))]
        e = d + way * -1 * rng.uniform(-0.10, 0.75) * (1 - 0.6 * (f > 0.95))
        r = size * rng.uniform(0.30, 0.55)
        line(L, (x, y), (x + math.cos(e) * r, y + math.sin(e) * r), tones[int(rng.integers(0, 3))])
    g = noise1(n, 26, seed + 5, 3, 0.6)
    cut = noise1(n, 40, seed + 6, 2)
    for q, c in ((1.0, snow[1]), (0.0, snow[0])):
        for i in range(0, n, 2):
            f = i / n
            if cut[i] < -0.55 and f > 0.1:
                continue
            t = max(0.8, load * (0.72 + 0.50 * g[i]) * (1 - 0.72 * f))
            spot(L, p[i, 0], p[i, 1] - t * 0.45 + q, t * 1.05, t * (0.80 - 0.12 * (q == 0)), c)


def forest(L, top, tones, seed=0, r=(2.4, 4.6), rows=4, x0=0, x1=W, drop=4.0, gap=1.25, keep=None):
    rng = np.random.default_rng(seed)
    for row in range(rows):
        x = x0 + rng.uniform(0, 3)
        while x < x1:
            q = rng.uniform(*r) * (0.85 + 0.10 * row)
            y = top[int(np.clip(x, 0, W - 1))] + row * drop + rng.uniform(-1.2, 1.2) - q * 0.3
            if keep is None or keep(x, y):
                t = int(np.clip(rng.integers(0, len(tones) - 1), 0, len(tones) - 2))
                o = q * rng.uniform(-0.5, 0.5)
                spot(L, x, y, q, q * 0.92, tones[t + 1])
                spot(L, x + o, y - q * 0.45, q * 0.7, q * 0.7, tones[t + 1])
                spot(L, x - q * 0.24, y - q * 0.38, q * 0.80, q * 0.66, tones[t])
            x += q * gap


def heap(L, x, y, w, h, tones, seed=0):
    q = (np.arange(W) + 0.5 - x) / (w / 2)
    top = np.round(y - h * np.sqrt(np.clip(1 - q**2, 0, 1)) + noise1(W, 9, seed, 2) * 0.8)
    m = (np.abs(q) < 1)[None] & (YY >= top[None]) & (YY < y + 1)
    L.put(m, tones[1])
    L.put(m & (YY < (top + 2)[None]), tones[0])


def bush(L, x, y, r, greens, seed=0):
    rng = np.random.default_rng(seed)
    for i in range(int(r * 2.6)):
        a, q = rng.uniform(0, 6.28), math.sqrt(rng.random())
        t = 1 if math.sin(a) * q > -0.1 else 0
        stamp(L, LEAF[int(rng.integers(len(LEAF)))], x + math.cos(a) * q * r * 1.25, y + math.sin(a) * q * r * 0.8, {"a": greens[t], "b": greens[t + 1]})


def ground(L, ctrl, tones, seed=0, amp=2.0, cell=16, rim=2):
    top = np.round(ridge(ctrl, amp, cell, seed, 3, 0.5))
    m = YY >= top[None]
    L.put(m, tones[1])
    L.put(m & (YY < (top + rim)[None]), tones[3])
    n = noise2(15, seed + 2, 3, 0.55, 2.4, 0.8)
    L.put(m & (YY >= (top + rim)[None]) & (n > 0.55), tones[2])
    L.put(m & (YY >= (top + 5)[None]) & (n < -0.85), tones[0])
    return top


def report(name, s):
    h = cv2.cvtColor(s.rgb, cv2.COLOR_RGB2HSV).astype(float)
    print("%-9s sat %.2f  val %.2f  colours %d" % (name, h[..., 1].mean() / 255, h[..., 2].mean() / 255, len(np.unique(s.rgb.reshape(-1, 3), axis=0))))


def sky(L, ys, colors, amp=2.0, cell=34, seed=0, d=9):
    a, c = [], [colors[0]]
    for i, y in enumerate(ys):
        a += [y - d, y + d]
        c += [mix(colors[i], colors[i + 1], 0.5), colors[i + 1]]
    steps(L, a, c, amp, cell, seed)


def stars(L, n, seed, color, y1, avoid=None):
    rng = np.random.default_rng(seed)
    for _ in range(n):
        x, y = int(rng.integers(2, W - 2)), int(rng.integers(3, y1))
        if avoid is not None and avoid(x, y):
            continue
        q = rng.random()
        L.px(x, y, mix(L.rgb[y, x], color, 0.45 + 0.5 * q))
        if q > 0.86:
            for u, v in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                L.px(x + u, y + v, mix(L.rgb[y, x + 2 if x + 2 < W else x], color, 0.30))


def billow(L, x, y, w, h, P, seed=0, n=13, tail=1.3):
    rng = np.random.default_rng(seed)
    lo, hi = P["cloud"]
    top, low = mix(hi, "#ffffff", 0.40), mix(lo, P["sky"][1], 0.40)
    peak = rng.uniform(0.35, 0.65)
    heads = []
    for i in range(n):
        f = (i + 0.5) / n
        e = math.exp(-(((f - peak) / 0.29) ** 2))
        r = h * (0.15 + 0.20 * e) * rng.uniform(0.80, 1.25)
        heads.append((x - w / 2 + w * f, y - h * 0.74 * e * rng.uniform(0.62, 1.05), r))
        if e > 0.35:
            heads.append((x - w / 2 + w * f + rng.uniform(-3, 3), y - h * 0.34 * e * rng.uniform(0.7, 1.1), r * rng.uniform(0.75, 1.0)))
    T = Layer()
    T.put(disc(x + (peak - 0.5) * w * 0.3, y, w * 0.45, h * 0.36), lo)
    for a, b, r in heads:
        spot(T, a, b, r * 1.14, r, lo)
    for a, b, r in sorted(heads, key=lambda q: q[1]):
        spot(T, a + r * 0.10, b + r * 0.14, r * 1.02, r * 0.92, lo)
        spot(T, a - r * 0.12, b - r * 0.16, r * 0.94, r * 0.78, hi)
        spot(T, a - r * 0.26, b - r * 0.40, r * 0.56, r * 0.36, top)
    T.on &= YY < y
    edge = T.on & ~tidy(T.on, 1)
    T.on &= ~edge
    for j, q in enumerate((tail, 1.06, 0.76)):
        o = rng.uniform(-0.05, 0.05) * w
        bar(T, round(x + o - w * q / 2), round(x + o + w * q / 2), y - 1 + j, lo if j == 0 else low)
    L.over(T)


def face(top, bottom=H):
    return (YY >= top[None]) & (YY < bottom)


def chisel(L, px, py, m, n, seed=0, ln=(3, 9), dark="#16202b", light="#eef3f6", amount=(0.20, 0.16), lit=0.4):
    rng = np.random.default_rng(seed)
    ys, xs = np.nonzero(m)
    for i in rng.integers(0, len(xs), n):
        x, y = int(xs[i]), int(ys[i])
        dx, dy = x - px, max(y - py, 0) + 10
        q = math.hypot(dx, dy)
        l = rng.uniform(*ln)
        base = L.rgb[y, x].copy()
        up = rng.random() < lit
        c = C(mix(base, light if up else dark, amount[1] if up else amount[0]))
        for a, b in thin([(x + dx / q * t, y + dy / q * t) for t in np.linspace(0, l, int(l * 2) + 2)]):
            if 0 <= a < W and 0 <= b < H and m[b, a] and (L.rgb[b, a] == base).all():
                L.rgb[b, a] = c


def snowcap(L, top, px, py, depth, tones, seed=0, fall=0.24):
    q = np.abs(np.arange(W) + 0.5 - px)
    n = noise1(W, 6, seed, 2, 0.6) * depth * 0.16 + np.maximum(noise1(W, 11, seed + 3, 2), 0) * depth * 0.42
    m = tidy((YY >= top[None]) & (YY < (py + depth * 0.74 - q * fall + n)[None]), 1)
    s = XX + 0.5 + noise2(8, seed + 1, 2, 0.5, 0.6, 2.0) * 2.2 > px + (YY - py) * 0.12
    L.put(m, tones[0])
    L.put(m & s, tones[1])
    return m


def pines(L, x0, x1, base, h, n, tones, seed=0, snow=None, wide=0.40):
    rng = np.random.default_rng(seed)
    pts = []
    for i in range(n):
        x = x0 + (x1 - x0) * (i + rng.uniform(0.15, 0.85)) / n
        y = base[int(np.clip(x, 0, W - 1))] if isinstance(base, np.ndarray) else base
        pts.append((x, y + rng.uniform(-1, 2), rng.uniform(*h)))
    for i, (x, y, q) in enumerate(sorted(pts, key=lambda p: p[1])):
        conifer(L, x, round(y), q, tones, snow, seed * 100 + i, wide)


def falls(L, pts, w0, w1, tones, seed=0, wet="#183a69", stones=4):
    rng = np.random.default_rng(seed)
    p = catmull(pts, 400)
    y0, y1 = int(p[0, 1]), int(p[-1, 1])
    ys = np.arange(y0, y1)
    c = np.interp(ys, np.maximum.accumulate(p[:, 1]), p[:, 0])
    f = (ys - y0) / max(1, y1 - y0)
    r = (w0 + (w1 - w0) * f**0.8) / 2
    l = c - r + noise1(len(ys), 7, seed, 2) * 0.9 * (0.4 + f)
    q = c + r + noise1(len(ys), 7, seed + 1, 2) * 0.9 * (0.4 + f)
    n = noise2(3, seed + 2, 2, 0.5, 0.5, 6.0)
    for y, a, b in zip(ys, l, q):
        bar(L, round(a) - 1, round(b) + 1, y, wet)
    for y, a, b in zip(ys, l, q):
        for u in range(max(0, round(a)), min(W, max(round(b), round(a) + 1))):
            e = n[y, u] - (0.9 if u == round(a) or u == round(b) - 1 else 0)
            L.px(u, y, tones[0] if e > 0.45 else tones[1] if e > -0.75 else tones[2])
    for i in range(stones):
        k = int(len(ys) * (0.30 + 0.60 * (i + rng.uniform(0.1, 0.9)) / stones))
        sg = 1 if i % 2 else -1
        x = c[k] + sg * r[k] * 0.9
        spot(L, x, ys[k], 1.9 + f[k], 1.4 + f[k] * 0.6, wet)
        spot(L, x - 0.5, ys[k] - 0.5, 1.2 + f[k], 0.7 + f[k] * 0.4, mix(wet, tones[2], 0.35))
    x, y = c[-1], y1
    for k in (1, 1, 1, 1, 0, 0, 0):
        spot(L, x + rng.uniform(-0.80, 0.80) * w1, y - rng.uniform(0, 1.5), rng.uniform(1.6, 2.8), rng.uniform(1.0, 1.8), tones[k], y + 1)


def sprite(L, rows, x, base, table, flip=False):
    w = max(len(r) for r in rows)
    x0, y0 = int(round(x - w / 2)), int(round(base)) - len(rows)
    for j, r in enumerate(rows):
        r = r.ljust(w)
        for i, k in enumerate(r[::-1] if flip else r):
            if k in table:
                L.px(x0 + i, y0 + j, table[k])


LANTERN = [
    "         e         ",
    "        elb        ",
    "        lbd        ",
    "        lbd        ",
    "       elbbd       ",
    "     mmllbbbd      ",
    "   mmmlllbbbbdd    ",
    " mmmmnlllbbbbbddd  ",
    "emmnnlllbbbbbbbdddd",
    "elllllbbbbbbbbddddd",
    " d  ddddddddddd  d ",
    "    lbdddddddbd    ",
    "    lbgggdgoobd    ",
    "    lbgggdgoobd    ",
    "    lbgggdgoobd    ",
    "    lbdddddddbd    ",
    "    lbbbbbbbbbd    ",
    "   eelllbbbbbddd   ",
    "   llbbbbbbbdddd   ",
    "     ddddddddd     ",
    "      elbbbdd      ",
    "      ddddddd      ",
    "       lbbbd       ",
    "       lbbbd       ",
    "       lbbbd       ",
    "       llbbd       ",
    "       lbbbd       ",
    "       lbbbd       ",
    "       lbbbd       ",
    "       lbbdd       ",
    "      elbbbdd      ",
    "    eelllbbbddd    ",
    "   mllbbbbbbdddd   ",
    "  mmmlbbbbbbbdddd  ",
]


def lantern(L, x, base, tones, moss, glow=("#fdebb8", "#f0c481")):
    sprite(L, LANTERN, x, base, dict(d=tones[0], b=tones[1], l=tones[2], e=tones[3], m=moss[0], n=moss[1], g=glow[0], o=glow[1]))


CABIN = [
    "                    www        ",
    "                    ccd        ",
    "         wwwwwwwwwwwccdww      ",
    "       wwwwwwwwwwwwwwwwwwww    ",
    "      wwwwwwwwwwwwwwwwwwwwwww  ",
    "     wwwwwwwwwwwwwwwwwwwwwwws  ",
    "    wwwwwwwwwwwwwwwwwwwwwwwsss ",
    "   wwwwwwwwwwwwwwwwwwwwwwwssss ",
    "  wwwsswwwwwwwsswwwwwwwswsssss ",
    " rrrrrrrrrrrrrrrrrrrrrrrrrrrrrr",
    "   iijjjjjjjjjjjjjjjjjjjjkkkk  ",
    "   ijyyyojjjkkkkkjjjyyyojkkkk  ",
    "   iiyyyojjikhhhkjjiyyyojkkkk  ",
    "   ijyyoojjjkhhhkjjjyyoojkkkk  ",
    "   iiooooijikhhhkjjiooooikkkk  ",
    "   ijjjjjjjjkhhhkjjjjjjjjkkkk  ",
    "   iijjjjjjikhhhkjjijjjjjkkkk  ",
]


def cabin(L, x, base, roof, wood, glow=("#ffe6a6", "#f2b56a"), door="#3a2a26", flip=False):
    sprite(L, CABIN, x, base, dict(w=roof[0], s=roof[1], r=roof[2], i=wood[0], j=wood[1], k=wood[2], c=wood[1], d=wood[2], h=door, y=glow[0], o=glow[1]), flip)


def smoke(L, x, y, h, color, seed=0, lean=10, k=0.60):
    n = int(h)
    path = [(x + lean * f**1.4 + math.sin(f * 8 + seed) * 2.4 * f, y - f * h, 1.0 + 3.0 * f, k * (1 - f) ** 0.9) for f in (i / n for i in range(n))]
    a = np.zeros((H, W))
    for u, v, r, q in path:
        a = np.maximum(a, disc(u, v, r * 1.1, r) * (round(q * 7) / 7))
    L.rgb[:] = (L.rgb * (1 - a[..., None]) + C(color) * a[..., None]).round().astype(np.uint8)


FIN = ["         a", "       aab", "      abb ", "     abbb ", "    abbbb ", "   abbbbb ", "  abbbbbb ", " abbbbbbbb", "abbbbbbbbb"]


def farfin(L, x, y, tones, foam):
    sprite(L, FIN, x, y, {"a": tones[0], "b": tones[1]})
    bar(L, x - 9, x + 11, y, foam[0])
    bar(L, x - 14, x - 6, y + 2, foam[1])
    bar(L, x + 2, x + 15, y + 2, foam[1])


def pagoda(L, x, base, n=4, w=13, roof=("#6c6e7c", "#4a4a58"), wall=("#c98f86", "#a8605f", "#7a4249"), haze=None, step=9):
    if haze:
        roof, wall = [mix(c, haze[0], haze[1]) for c in roof], [mix(c, haze[0], haze[1]) for c in wall]
    x = math.floor(x) + 0.5
    y = base
    for i in range(n):
        b, r = w * 0.56 - i * 0.9, w - i * 1.5
        l, q = round(x - b), round(x + b)
        for v in range(5):
            bar(L, l, q, y - 1 - v, wall[1])
            bar(L, l, l + 1, y - 1 - v, wall[0])
            bar(L, q - 2, q, y - 1 - v, wall[2])
        for u in range(l + 2, q - 2, 3):
            bar(L, u, u + 1, y - 3, wall[2])
            bar(L, u, u + 1, y - 2, wall[2])
        bar(L, l, q, y - 5, wall[2])
        t = y - 6
        for v, (k, c) in enumerate(((0, 1), (-1.5, 0), (-3.5, 0), (-5.5, 0))):
            if r + k > 1:
                bar(L, round(x - r - k), round(x + r + k), t - v, roof[c])
                bar(L, round(x + (r + k) * 0.35), round(x + r + k), t - v, roof[1])
        L.px(round(x - r) - 1, t - 1, roof[1])
        L.px(round(x + r), t - 1, roof[1])
        y -= step
    for v in range(9):
        L.px(x, y - 1 - v, roof[1] if v % 3 else roof[0])


def bridge(L, x, y, w, rise, tones):
    for i in range(-w, w + 1):
        t = round(y - rise * (1 - (i / w) ** 2))
        bar(L, x + i, x + i + 1, t - 4, tones[0])
        if i % 5 == 0:
            L.put(rect(x + i, t - 5, x + i + 1, t), tones[1])
        bar(L, x + i, x + i + 1, t, tones[0])
        bar(L, x + i, x + i + 1, t + 1, tones[1])
        bar(L, x + i, x + i + 1, t + 2, tones[2])


BIRD = [["a   a", " a a ", "  a  "], ["aa aa", "  a  "], [" a a ", "a a a"], ["a a", " a "], ["aaa  ", "  aaa"]]


def birds(L, pts, color):
    for k, (x, y, q) in enumerate(pts):
        sprite(L, BIRD[q], x, y, {"a": color})


def pads(L, pts, tones, bloom=None):
    for k, (x, y, r) in enumerate(pts):
        bar(L, x - r + 1, x + r - 1, y - 1, tones[0])
        bar(L, x - r, x + r, y, tones[0])
        bar(L, x - r + 1, x + r - 1, y + 1, tones[1])
        L.px(x + (1 if k % 2 else -1), y, tones[1])
        if bloom and k % 3 == 0:
            sprite(L, [" a ", "aba"], x, y, {"a": bloom[0], "b": bloom[1]})


def reeds(L, x, y, w, n, h, tones, seed=0):
    rng = np.random.default_rng(seed)
    for i in range(n):
        a = x + rng.uniform(-0.5, 0.5) * w
        q, lean = h * rng.uniform(0.6, 1.05), rng.uniform(-4, 4)
        blade(L, a, y, q, lean, tones[int(rng.integers(0, 2))])
        if i % 2 == 0:
            t = round(y - q)
            L.put(rect(round(a + lean) - 1, t - 5, round(a + lean) + 1, t), tones[2])
            L.put(rect(round(a + lean), t - 5, round(a + lean) + 1, t), tones[3])
            L.px(round(a + lean) - 1, t - 7, tones[1])
            L.px(round(a + lean) - 1, t - 6, tones[1])


def grain(L, m, n, seed=0, dark="#0d1218", light="#ffffff", amount=(0.18, 0.12), lit=0.45):
    rng = np.random.default_rng(seed)
    ys, xs = np.nonzero(m)
    if not len(xs):
        return
    for i in rng.integers(0, len(xs), n):
        x, y = int(xs[i]), int(ys[i])
        up = rng.random() < lit
        c = mix(L.rgb[y, x], light if up else dark, amount[1] if up else amount[0])
        for u in range(int(rng.integers(1, 4))):
            if x + u < W and m[y, x + u]:
                L.px(x + u, y, c)


TOAD = [[" aab ", "acabb", "  e  ", "  ef "], [" ab ", "aabb", " e  ", " e  "], ["  aab  ", " acaabb", "aaacabb", "  eef  ", "  eef  ", "  eef  "]]


def toads(L, pts, cap=("#d9764f", "#a94b3b", "#f4d8b0"), stem=("#ead9bd", "#b99c80")):
    for x, y, k in pts:
        sprite(L, TOAD[k], x, y, dict(a=cap[0], b=cap[1], c=cap[2], e=stem[0], f=stem[1]))


def shine(L, x, y0, y1, w, color, seed=0, gap=2, k=0.85):
    rng = np.random.default_rng(seed)
    y = y0
    while y < y1:
        f = (y - y0) / (y1 - y0)
        q = w * rng.uniform(0.45, 1.0) * (1 - 0.45 * f)
        a, b = max(0, round(x + rng.uniform(-1, 1) - q)), min(W, round(x + rng.uniform(-1, 1) + q))
        if rng.random() > f * 0.75:
            L.rgb[y, a:b] = (L.rgb[y, a:b] * (1 - k) + C(color) * k).round().astype(np.uint8)
        y += int(rng.integers(1, gap + 1)) + int(f * 2)


DEEP = dict(sky=("#1f3f73", "#2c5590", "#3d6eab", "#5b8dc4"), cloud=("#6f9fd2", "#a3c6ea"), moon=("#fdf6df", "#e7dfc8"), halo=("#5f8fc4", "#4a7cb4"),
            hills=(("#4f7fb5", "#6492c4"), ("#3a669c", "#4f7db2"), ("#28507f", "#3c6797"), ("#183558", "#274a72")), water=("#1f5a94", "#5fb4ea", "#17477a"),
            bark=("#0d1830", "#172645", "#26395f", "#3c5482", "#5b76a6"))
SPRING = dict(sky=("#62a9e8", "#7fbdf0", "#9fd0f5", "#c8e6fa"), cloud=("#f7cfdd", "#fff1f4"), moon=("#fff6e4", "#ffe6d2"), halo=("#d8ecfb", "#bfe0f8"),
              hills=(("#8fb8e0", "#abcdec"), ("#6fae9f", "#8fc6b3"), ("#4d9a80", "#6cb498"), ("#2f7a63", "#48937a")), water=("#3fa9c4", "#a6ecf2", "#2c8fb0"),
              bark=("#33201f", "#4b302d", "#6d4841", "#94665a", "#bd8c7b"))
EMBER = dict(sky=("#7668a8", "#a878b0", "#e0829c", "#ff9c86", "#ffc183"), cloud=("#f58f96", "#ffc3a4"), moon=("#fff0bd", "#ffdc98"), halo=("#ffd394", "#ffb888"),
             hills=(("#9a74ac", "#c78aa6"), ("#77579a", "#a06c98"), ("#5a3d72", "#844f78"), ("#3a2550", "#5a3758")), water=("#e88a90", "#ffd99a", "#a868a0"),
             bark=("#2a1420", "#43202a", "#6b3334", "#95503f", "#c27a55"))
FROST = dict(sky=("#6f9fe0", "#93b9ee", "#bcd2f6", "#ffd9d6", "#ffe7cf"), cloud=("#ffd3d3", "#fff0e8"), moon=("#fffbe8", "#ffefcf"), halo=("#ffeccf", "#ffdcd2"),
             hills=(("#8db4ea", "#b4d0f5"), ("#6a98d8", "#8db4e6"), ("#4877bb", "#6c98d2"), ("#2c5594", "#4a76b2")), water=("#74aae6", "#c8e8fb", "#5a90d2"),
             bark=("#14284a", "#1f3a66", "#335488", "#5077ad", "#7ba0d0"))
GREEN = ("#b9dc84", "#86c274", "#56a267", "#327d5a", "#1f5a4a")
MOSS = ("#8ccf9a", "#5cab88", "#3a8578", "#245f66", "#17424f")
RUST = ("#ffb066", "#f58a4c", "#d9603f", "#a83e3c", "#702a38")
SNOW = ("#ffffff", "#e3f0fd", "#bcd8f5", "#8db6e6")
WOODS = ("#ff9a50", "#f58446", "#e36c40", "#cb573d", "#ae463f", "#8d3841", "#6c2c40", "#4f2239")
BELLS = ("#e6e6ff", "#bcbdff", "#8d8ff5", "#6264cc", "#3f3f90")


def fir(L, x, y, h, needle, snow=None, seed=0, tiers=6, wide=0.50, load=1.0):
    rng = np.random.default_rng(seed)
    L.put(rect(round(x) - 2, y - 5, round(x) + 2, y + 1), needle[0])
    wild = rng.random((H, W))
    for i in reversed(range(tiers)):
        g = (i + 1) / tiers
        t = y - 3 - h + h * 0.90 * i / tiers
        d = h * 1.62 / tiers * (0.78 + 0.30 * g)
        w = h * wide / 2 * g**0.80 * rng.uniform(0.94, 1.06)
        jag = rng.integers(0, 4, W)
        lift = noise1(W, 5, seed * 10 + i, 2)
        cut = (0.34 if i else 0.20) + (0.17 + 0.12 * lift) * load
        for v in range(round(t), round(t + d) + 2):
            f = max(0.0, (v + 0.5 - t) / d)
            r = w * min(f, 1.0) ** 0.86
            for u in range(math.floor(x - r), math.ceil(x + r)):
                if not (0 <= u < W and 0 <= v < H):
                    continue
                q = (u + 0.5 - x) / w
                if v > t + d - jag[u] - 2.2 * abs(q) * (1 - abs(q)) * 2:
                    continue
                c = needle[2] if q < -0.42 else needle[1] if q < 0.20 else needle[0]
                if wild[v, u] < 0.10 and c != needle[0]:
                    c = needle[0] if c == needle[1] else needle[1]
                if snow and f < cut[u] and f > 0.02:
                    c = snow[0] if q < 0.16 and f < cut[u] - 1.4 / d else snow[1]
                L.px(u, v, c)


def sprigs(L, ctrl, P, n, seed, r=(2.3, 2.7), spread=5.0, dim=1):
    rng = np.random.default_rng(seed)
    p = catmull(ctrl, 200)
    for _ in range(n):
        x, y = p[int(rng.uniform(0.02, 0.99) * 199)]
        a, b = x + rng.normal() * spread, y + rng.normal() * spread * 0.8
        if rng.random() < 0.4:
            line(L, (x, y), (a, b), P["bark"][2])
        sakura(L, math.floor(a) + 0.5, math.floor(b) + 0.5, r[int(rng.integers(0, 2))], rng.choice([-1, 1]) * math.pi / 2, dim if rng.random() < 0.7 else 0)


def flies(L, pts, color, glow):
    for x, y in pts:
        for u, v in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            if 0 <= x + u < W and 0 <= y + v < H:
                L.px(x + u, y + v, mix(L.rgb[y + v, x + u], glow, 0.45))
        L.px(x, y, color)


def graphite(P=DEEP):
    L = Layer()
    sky(L, (44, 92, 136), P["sky"], 6, 70, 3)
    stars(L, 120, 5, "#ffffff", 118, lambda x, y: (x - 318) ** 2 + (y - 62) ** 2 < 46**2)
    moon_on(L, 318.5, 62.5, 27, P, (5, 11), seed=6)
    billow(L, 84, 62, 112, 30, P, 3, 12)
    billow(L, 214, 100, 62, 15, P, 5, 9)
    cloud(L, 306, 84, 96, P, 5, 5)
    cloud(L, 236, 36, 84, P, 8, 4)
    cloud(L, 34, 26, 70, P, 9, 4)
    far, snow = ("#79a9da", "#6798cd", "#5586bd"), "#dcefff"
    for x, y, a, b, s in ((262, 104, 0.62, 0.66, 5), (212, 122, 0.55, 0.5, 6), (330, 88, 0.62, 0.7, 7), (40, 96, 0.6, 0.62, 8)):
        t = crag(L, x, y, a, b, far, s, 200, 3.0, 3.6, streak=(snow, 0.95), cap=3)
        chisel(L, x, y, face(t, 200), 260, s, (2, 6), "#23487c", "#ffffff", (0.16, 0.16))
    veil(L, 128, 176, "#86b4e0", 4, 12, 4, last=0.75)
    mid = ("#4f84c2", "#3f72b0", "#32619d")
    t = crag(L, -14, 90, 0.6, 0.62, mid, 14, 210, 4.0, 3.4, streak=("#a9d2f6", 0.8), cap=1.5)
    chisel(L, -14, 90, face(t, 210) & (XX < 170), 300, 3, (3, 8), "#12305c", "#d8ecff", (0.20, 0.14))
    t = crag(L, 408, 62, 0.72, 0.5, mid, 15, 210, 4.0, 3.4, streak=("#cde8ff", 1.0), cap=2.5)
    chisel(L, 408, 62, face(t, 210), 320, 4, (3, 8), "#12305c", "#d8ecff", (0.20, 0.14))
    veil(L, 160, 206, "#6ea4d8", 4, 22, 4, last=0.7)
    t = crag(L, 470, 8, 0.80, 0.6, ("#3b6cab", "#2b5792", "#1e4478"), 34, 214, 5.0, 3.4, light=0.55, streak=("#d6edff", 1.0), smooth=7, cap=3, least=6, slim=2.8)
    chisel(L, 470, 8, face(t, 200), 760, 5, (3, 11), "#0c2247", "#bfe0ff", (0.24, 0.13))
    foam = ("#ffffff", "#cfeaff", "#93c8f5")
    fog = dict(P, cloud=("#8cbbe6", "#b9dcf8"))
    cloud(L, 372, 186, 70, fog, 11, 4)
    cloud(L, 250, 182, 96, fog, 12, 4)
    cloud(L, 132, 178, 80, fog, 13, 4)
    shore = hill(L, [(0, 186), (70, 192), (150, 186), (240, 191), (330, 186), (380, 192), (420, 190), (480, 176)], ("#2a5690", "#3f70ab"), None, 2.0, 24, 31, trees=(50, 1.4, 3.0))
    dark = ("#153662", "#235088")
    pines(L, 96, 330, shore + 5, (6, 15), 40, dark, 3)
    pines(L, 336, 392, shore + 4, (8, 18), 12, dark, 4)
    pines(L, 412, 480, shore + 6, (12, 30), 15, ("#0f2a50", "#1c4373"), 5)
    falls(L, [(416, 84), (412, 102), (411, 118), (405, 136), (404, 152), (398, 172), (396, 197)], 3, 10, foam, 2)
    lake(L, 197, P, 2, 40, 0.42)
    ripples(L, 199, 266, 60, "#2f73b4", 21, 5, 24)
    ripples(L, 202, 266, 34, P["water"][1], 3, 4, 20)
    ripples(L, 200, 266, 34, P["water"][2], 8, 6, 26)
    light = dict(P, water=("#1f5a94", "#6cc2f5", "#17477a"), moon=("#eaf7ff", "#a9dcfb"))
    glade(L, 318, 200, 264, 11, 26, light, 5)
    shine(L, 396, 199, 226, 7, "#cdeaff", 3)
    farfin(L, 236, 218, ("#78b2e6", "#102f5a"), ("#8fd0fb", "#3f8ac8"))
    b = P["bark"]
    T = Layer()
    stone = ("#0f2140", "#1d3a66", "#2f5a93", "#7fb2e4")
    boulder(T, 20, 178, 74, 46, stone, 1, MOSS[1:3], 3)
    boulder(T, 74, 202, 52, 34, stone, 2, MOSS[2:4], 2)
    top = ground(T, [(0, 172), (36, 184), (84, 200), (130, 222), (184, 243), (232, 258), (280, 272), (480, 290)], (b[0], "#13294c", "#1c3c68", MOSS[2]), 6, 2.4, 18)
    boulder(T, 120, 230, 46, 24, stone, 4, MOSS[2:4], 2)
    boulder(T, 178, 252, 40, 18, stone, 6)
    boulder(T, 18, 236, 64, 40, stone, 3, MOSS[1:3], 3)
    boulder(T, 74, 268, 78, 36, stone, 5, MOSS[2:4], 2)
    boulder(T, 226, 266, 34, 13, stone, 8)
    boulder(T, 262, 272, 26, 9, stone, 9)
    grain(T, T.on, 900, 3, "#081428", "#bfe0ff", (0.28, 0.13))
    for x, w, n, h, s in ((44, 40, 34, 14, 1), (98, 26, 26, 12, 2), (150, 30, 26, 11, 3), (206, 26, 20, 10, 4), (4, 20, 20, 15, 5), (250, 20, 14, 8, 6)):
        grass(T, x, top[int(x)] + 5, w, n, h, MOSS[0:4], s)
    grass(T, 20, 268, 50, 46, 20, MOSS[0:4], 7)
    grass(T, 128, 268, 50, 38, 15, MOSS[0:4], 8)
    reeds(T, 206, 268, 26, 11, 30, (MOSS[1], MOSS[2], "#6d5a78", "#43385c"), 5)
    L.over(T)
    for x, y, h, d, s in ((30, 262, 38, 9, 1), (42, 266, 30, 12, 2), (18, 266, 28, -8, 3), (58, 262, 24, 10, 4), (108, 232, 20, -7, 5), (134, 262, 24, 10, 6), (8, 240, 22, 7, 7), (92, 268, 26, -8, 8)):
        bluebell(L, x, y, h, d, s, MOSS[1], BELLS)
    for x, y, r, q in ((92, 246, 5.2, 0.3), (103, 252, 5.6, 1.1), (112, 245, 4.6, 0.7), (156, 250, 5.0, 0.2), (166, 256, 4.6, 1.0), (62, 208, 4.4, 0.5), (72, 212, 4.8, 0.1), (146, 262, 4.4, 0.4), (30, 214, 4.2, 0.8)):
        sakura(L, x, y, r, q, 0, pink=WHITE)
    flies(L, [(52, 172), (88, 186), (118, 204), (66, 226), (150, 232), (190, 238), (24, 206), (136, 246)], "#fff6c4", "#ffe58a")
    T = Layer()
    limb(T, [(506, 44), (470, 24), (432, 18), (392, 24), (352, 16)], 5.4, 1.0, P, 2)
    limb(T, [(470, 24), (446, 46), (418, 52), (396, 66)], 2.8, 1.0, P, 3)
    limb(T, [(440, 18), (408, 4), (372, 0)], 2.4, 1.0, P, 4)
    L.over(T)
    leaf = ("#7fe0ac", "#4bb98e", "#2b8a7a", "#1a5f62")
    for q, n, s in (([(450, 20), (432, 18), (392, 24), (350, 16)], 78, 1), ([(462, 32), (446, 46), (418, 52), (394, 67)], 64, 2), ([(430, 12), (408, 4), (368, 0)], 50, 3), ([(486, 32), (470, 24), (456, 22)], 26, 4)):
        leafy(L, q, leaf, b[1], n, s, 4.8)
    return L


def sakura_lake(P=SPRING):
    L = Layer()
    sky(L, (54, 104, 150), P["sky"], 6, 70, 13)
    billow(L, 74, 62, 122, 40, P, 3, 14)
    billow(L, 22, 114, 74, 20, P, 14, 10)
    billow(L, 250, 116, 84, 22, P, 6, 11)
    cloud(L, 186, 34, 66, P, 5, 5)
    cloud(L, 166, 142, 80, P, 7, 4)
    billow(L, 452, 152, 84, 20, P, 9, 10)
    rock = ("#b4cdf2", "#98b8e8", "#7fa3dc")
    t = crag(L, 356, 100, 0.44, 0.46, rock, 5, 200, 2.6, 2.8, wob=0.08, smooth=7)
    chisel(L, 356, 100, face(t, 190), 420, 7, (3, 9), "#4f78bd", "#ffffff", (0.22, 0.26))
    m = snowcap(L, t, 356, 100, 34, ("#ffffff", "#dce9fc"), 4)
    chisel(L, 356, 100, m, 60, 8, (3, 8), "#7fa3dc", "#ffffff", (0.26, 0.30))
    hill(L, [(0, 150), (90, 158), (180, 166), (260, 172), (330, 168), (480, 160)], ("#7fbfc0", "#a5d8d4"), 178, 2.4, 40, 21, trees=(90, 1.2, 2.6))
    veil(L, 166, 186, "#c4e8f0", 3, 5, 2, last=0.5)
    top = hill(L, [(0, 150), (60, 156), (130, 172), (200, 182), (260, 185), (330, 182), (400, 171), (480, 162)], P["hills"][2], None, 2.0, 30, 25)
    pagoda(L, 132, 176, 5, 13, ("#5f7096", "#43517a"), ("#ff9d8f", "#e2655f", "#a8434f"), ("#c4e8f8", 0.12))
    forest(L, top, ("#a9e09a", "#79c98a", "#52aa7e", "#33866d"), 4, (2.6, 5.2), 4, drop=4.6, gap=1.15)
    rng = np.random.default_rng(3)
    for x, n in ((92, 6), (112, 5), (154, 6), (186, 7), (226, 3), (296, 6), (344, 5), (380, 8), (420, 6), (452, 6)):
        for _ in range(n):
            q = rng.uniform(2.4, 5.0)
            u, v = x + rng.normal() * 9, min(185.0, top[int(x)] + rng.uniform(2, 14)) - q * 0.2
            t = int(rng.integers(1, 3))
            spot(L, u, v, q, q * 0.9, PINK[t + 1], 189)
            spot(L, u + q * 0.7, v + q * 0.2, q * 0.7, q * 0.7, PINK[t + 1], 189)
            spot(L, u - q * 0.2, v - q * 0.35, q * 0.95, q * 0.72, PINK[t], 189)
            spot(L, u - q * 0.4, v - q * 0.55, q * 0.45, q * 0.32, PINK[t - 1], 189)
    lake(L, 189, P, 4, 40, 0.46)
    ripples(L, 191, 264, 60, "#5cc0d6", 23, 5, 24)
    ripples(L, 194, 264, 40, P["water"][1], 13, 5, 24)
    ripples(L, 192, 264, 30, P["water"][2], 18, 6, 28)
    b = P["bark"]
    T = Layer()
    stone = ("#4a5a78", "#6d80a0", "#9bb0c9", "#dbe8f2")
    boulder(T, 50, 206, 78, 40, stone, 11, GREEN[1:3], 4)
    top = ground(T, [(0, 190), (30, 204), (84, 212), (126, 226), (176, 242), (228, 256), (276, 272), (480, 290)], ("#1f5f50", "#2e7d5c", "#46a06a", GREEN[0]), 7, 2.4, 18)
    boulder(T, 142, 240, 48, 22, stone, 12, GREEN[1:3], 3)
    boulder(T, 200, 262, 44, 17, stone, 13, GREEN[1:3], 2)
    boulder(T, 246, 272, 34, 13, stone, 15)
    boulder(T, 274, 274, 20, 8, stone, 16)
    grain(T, T.on, 700, 3, "#12402f", "#ffffff", (0.18, 0.14))
    heap(T, 142, 248, 66, 6, ("#46a06a", "#2e7d5c"), 1)
    heap(T, 200, 268, 60, 5, ("#46a06a", "#2e7d5c"), 2)
    lantern(T, 104, 226, stone, GREEN[1:3], ("#fff3bf", "#ffcf7a"))
    for x, w, n, h, s in ((12, 34, 34, 16, 1), (84, 24, 22, 12, 2), (118, 18, 16, 11, 5), (166, 34, 28, 12, 3), (222, 24, 20, 10, 4)):
        grass(T, x, top[int(x)] + 5, w, n, h, GREEN[0:4], s)
    grass(T, 40, 270, 90, 66, 21, GREEN[0:4], 5)
    grass(T, 150, 270, 60, 40, 15, GREEN[0:4], 6)
    L.over(T)
    for x, y, R, n, s in ((14, 222, 8.0, 4, 1), (44, 236, 8.6, 4, 2), (78, 250, 7.8, 4, 3), (20, 256, 8.4, 4, 4), (122, 262, 7.0, 3, 5), (8, 194, 6.4, 3, 6), (54, 262, 7.0, 4, 7)):
        bush(L, x, y + 5, R * 1.6, GREEN[1:5], s)
        posy(L, x, y, R, n, s, P)
    for x, y, r, q in ((96, 240, 4.4, 0.3), (104, 246, 4.8, 1.1), (160, 258, 4.4, 0.6), (168, 262, 4.0, 0.2)):
        sakura(L, x, y, r, q, 0, pink=WHITE)
    pads(L, [(236, 244, 7), (252, 251, 6), (218, 236, 5), (270, 260, 7), (290, 254, 5), (258, 240, 4), (306, 263, 6)], ("#8fdc8a", "#4fae7c"), (PINK[1], PINK[3]))
    T = Layer()
    limb(T, [(506, 142), (474, 98), (440, 56), (402, 24), (366, -14)], 15.0, 8.0, P, 2)
    limb(T, [(440, 56), (398, 60), (356, 48), (318, 60), (292, 56)], 5.0, 1.0, P, 3)
    limb(T, [(410, 28), (364, 26), (322, 10), (276, 16)], 4.6, 1.0, P, 4)
    limb(T, [(474, 98), (446, 108), (420, 102), (396, 116)], 3.8, 1.0, P, 5)
    limb(T, [(446, 60), (462, 28), (476, -6)], 4.0, 2.0, P, 6)
    limb(T, [(490, 120), (470, 146), (452, 156)], 3.0, 1.0, P, 7)
    twig(T, [(356, 49), (346, 66), (348, 82)], P, 2)
    twig(T, [(420, 103), (416, 124), (420, 138)], P, 2)
    twig(T, [(318, 11), (300, -2)], P, 2)
    twig(T, [(380, 54), (376, 70), (382, 84)], P, 1)
    L.over(T)
    for q, n, s in (([(440, 56), (398, 60), (356, 48), (318, 60), (288, 56)], 34, 1), ([(410, 28), (364, 26), (322, 10), (270, 16)], 34, 2), ([(474, 98), (446, 108), (420, 102), (392, 117)], 22, 3), ([(446, 60), (462, 28), (476, 0)], 14, 4), ([(490, 120), (470, 146), (450, 157)], 12, 5)):
        sprigs(L, q, P, n, s)
    for x, y, R, n, s in ((290, 56, 8.0, 4, 11), (320, 58, 7.4, 4, 12), (349, 86, 7.6, 4, 13), (358, 48, 8.0, 4, 14), (394, 60, 7.0, 3, 15), (274, 16, 8.0, 4, 16), (304, 12, 7.0, 3, 17), (328, 12, 8.2, 4, 18), (362, 25, 7.6, 4, 19),
                          (394, 118, 7.6, 4, 20), (421, 142, 7.8, 4, 21), (424, 104, 7.4, 4, 22), (452, 106, 6.4, 3, 23), (462, 30, 8.0, 4, 24), (430, 14, 7.8, 4, 25), (470, 62, 7.2, 3, 26), (424, 62, 6.2, 3, 27), (474, 130, 7.0, 3, 28), (382, 86, 6.2, 3, 29), (450, 158, 7.0, 4, 30), (396, 24, 6.4, 3, 31)):
        posy(L, x, y, R, n, s, P)
    drift(L, 38, 7, lambda x, y: (x > 260 and y < 150) or (x < 130 and y > 110))
    rng = np.random.default_rng(12)
    for _ in range(34):
        x, y = rng.uniform(170, 476), rng.uniform(198, 264)
        t = int(rng.integers(0, 3))
        L.put(rect(round(x), round(y), round(x) + 3, round(y) + 1), PINK[t])
        L.px(round(x) + 1, round(y) + 1, PINK[t + 1])
    return L


def autumn_river(P=EMBER):
    L = Layer()
    sky(L, (40, 84, 124, 154), P["sky"], 6, 70, 23, 8)
    moon_on(L, 348.5, 142.5, 34, P, (6, 13), marks=False)
    billow(L, 64, 60, 120, 34, P, 3, 14)
    billow(L, 30, 108, 80, 18, P, 4, 10)
    billow(L, 214, 70, 74, 17, P, 8, 10)
    cloud(L, 142, 120, 96, P, 5, 5)
    cloud(L, 320, 124, 92, P, 6, 4)
    cloud(L, 438, 118, 90, P, 7, 5)
    birds(L, [(262, 104, 0), (274, 98, 1), (286, 104, 0), (298, 111, 3), (252, 111, 3), (310, 118, 1)], "#6b4a7a")
    for c, tone, fog, s, n in (([(0, 160), (80, 148), (170, 168), (260, 162), (360, 174), (480, 152)], P["hills"][0], 178, 33, 90), ([(0, 156), (70, 166), (180, 180), (290, 177), (400, 184), (480, 168)], P["hills"][1], 192, 35, 120)):
        t = hill(L, c, tone, fog, 2.3, 34, s, trees=(n, 1.0, 2.4))
        grain(L, face(t, 200) & (YY < (t + 14)[None]), 420, s, "#4a2f74", "#ffb8a8", (0.16, 0.12), 0.35)
    ys = np.arange(H, dtype=float)
    q = catmull([(338, 184), (342, 189), (362, 196), (384, 205), (376, 217), (344, 230), (326, 246), (352, 262), (404, 280)], 400)
    mid = np.interp(ys, np.maximum.accumulate(q[:, 1]), q[:, 0])
    g = np.clip((ys - 186) / 84, 0, 1)
    wid = 3 + 9 * g + 46 * g**1.6
    base = hill(L, [(0, 176), (80, 182), (200, 188), (300, 187), (400, 187), (480, 178)], P["hills"][2], None, 1.6, 26, 36)
    L.put(YY >= base[None], WOODS[1])
    L.put(YY >= (base + 9)[None], WOODS[5])

    def bank(x, y, pad=4.0):
        i = int(np.clip(y + 3, 0, H - 1))
        return (abs(x - mid[i]) > wid[i] + pad or y < 184) and not (420 < x < 474 and 199 < y < 212)

    for k, (d, r) in enumerate(((0, (2.4, 4.2)), (9, (2.8, 4.8)), (20, (3.4, 5.8)), (34, (4.2, 6.8)), (51, (5.0, 7.8)), (70, (5.8, 8.8)))):
        forest(L, base + d, WOODS[k : k + 3], 40 + k, r, 3, drop=4.8 + k, gap=0.98, keep=bank)
    m = (np.abs(XX + 0.5 - mid[:, None]) < np.round(wid)[:, None]) & (YY >= 187)
    rng = np.random.default_rng(9)
    for i in range(520):
        x, y = rng.uniform(0, W), rng.uniform(192, 268)
        i0 = int(np.clip(x, 0, W - 1))
        if y < base[i0] + 4 or not bank(x, y, 6):
            continue
        k = int(np.clip((y - base[i0]) / 14, 0, 5))
        L.px(x, y, WOODS[max(0, k - 1)] if rng.random() < 0.6 else "#ffc06a")
        if rng.random() < 0.5:
            L.px(x + 1, y, WOODS[max(0, k - 1)])
    L.put(m, P["water"][0])
    rng = np.random.default_rng(4)
    for y in range(188, H):
        w = wid[y]
        for c, k, z in ((P["water"][2], 0.75, (0.5, 0.98)), (P["water"][1], 0.85, (0.35, 0.72)), (P["moon"][0], 0.60, (0.14, 0.40))):
            if rng.random() < k and y % (1 + int(g[y] * 2.2)) == 0:
                u = mid[y] - w * 0.12 + rng.uniform(-0.12, 0.12) * w
                h = w * rng.uniform(*z)
                if c == P["water"][2]:
                    for sg in (-1, 1):
                        v = mid[y] + sg * w * rng.uniform(0.55, 0.9)
                        L.put(rect(round(v - w * 0.22), y, round(v + w * 0.22), y + 1) & m, c)
                else:
                    L.put(rect(round(u - h), y, round(u + h), y + 1) & m, c)
    e = np.zeros_like(m)
    for o in (1, -1):
        e |= np.roll(m, o, 1)
    L.put(e & ~m & (YY >= 190), WOODS[7])
    pine = ("#2c4a63", "#447085")
    for x, y, h, k in ((120, 206, 24, 1), (154, 214, 30, 2), (168, 218, 22, 3), (214, 222, 26, 4), (262, 236, 32, 5), (276, 240, 22, 6), (476, 212, 34, 7), (424, 236, 30, 8), (408, 226, 22, 9), (100, 202, 20, 10), (300, 214, 18, 11), (416, 202, 16, 12), (240, 206, 16, 13), (190, 208, 18, 14), (436, 244, 24, 15), (290, 246, 28, 16)):
        conifer(L, x, y, h, pine, None, k)
    bridge(L, 385, 211, 17, 6, ("#3a1b33", "#e39a62", "#4a2138"))
    edge = noise1(W, 9, 5, 3) * 1.6
    lawn = (np.abs(XX - 447) < 31) & (YY >= (199 + np.abs(np.arange(W) - 447) ** 2 / 150 + edge)[None]) & (YY < (212 - np.abs(np.arange(W) - 447) ** 2 / 190 + edge * 0.6)[None])
    L.put(lawn, "#f9a654")
    grain(L, lawn, 150, 7, "#d9693f", "#ffe08a", (0.45, 0.55), 0.6)
    smoke(L, 451, 187, 60, "#fff2e4", 3, 16)
    cabin(L, 446, 206, ("#7a3a5a", "#59284a", "#3a1b38"), ("#ffbf85", "#d98a5c", "#94544a"), ("#fff6b8", "#ffd06a"), "#5a2a34")
    for x, y in ((425, 208), (429, 209), (465, 209), (469, 208)):
        L.put(rect(x, y - 5, x + 1, y), "#6d3640")
    bar(L, 423, 431, 205, "#94544a")
    bar(L, 463, 472, 205, "#94544a")
    rng = np.random.default_rng(11)
    for x in range(417, 480, 4):
        r = rng.uniform(2.6, 4.2)
        u, v, t = x + rng.uniform(-1, 1), 213.5 - (x - 447) ** 2 / 200 + rng.uniform(-0.6, 1.4), int(rng.integers(3, 5))
        spot(L, u, v, r, r * 0.86, WOODS[t + 1])
        spot(L, u - r * 0.24, v - r * 0.36, r * 0.80, r * 0.62, WOODS[t])
        if rng.random() < 0.5:
            L.px(u - 1, v - r * 0.6, WOODS[t - 2])
    b = P["bark"]
    T = Layer()
    stone = ("#3c2140", "#5e3650", "#935a64", "#f0a88a")
    boulder(T, 50, 212, 74, 40, stone, 21, RUST[1:3], 3)
    top = ground(T, [(0, 196), (40, 212), (92, 220), (134, 234), (184, 250), (236, 264), (276, 276), (480, 300)], (b[0], b[1], b[2], RUST[2]), 9, 2.4, 18)
    boulder(T, 130, 246, 54, 26, stone, 22, RUST[1:3], 3)
    boulder(T, 200, 266, 46, 17, stone, 23, RUST[2:4], 2)
    boulder(T, 244, 272, 26, 9, stone, 24)
    grain(T, T.on, 800, 3, "#1c0c18", "#ffcaa0", (0.26, 0.15))
    for x, w, n, h, s in ((90, 30, 30, 13, 1), (166, 34, 28, 11, 2), (28, 40, 26, 13, 3), (222, 26, 18, 9, 4)):
        grass(T, x, top[int(x)] + 5, w, n, h, RUST[0:4], s)
    rng = np.random.default_rng(6)
    for _ in range(60):
        x = rng.uniform(0, 250)
        y = top[int(x)] + rng.uniform(3, 60)
        if y < H - 2:
            c = MAPLE2[int(rng.integers(0, 4))]
            L2 = [["ab"], ["a ", "ab"], [" a", "ab"]][int(rng.integers(0, 3))]
            stamp(T, L2, x, y, {"a": c, "b": MAPLE2[min(5, MAPLE2.index(c) + 1)]})
    L.over(T)
    T = Layer()
    limb(T, [(-8, 232), (8, 200), (20, 176), (40, 158)], 4.4, 1.0, P, 12)
    limb(T, [(12, 192), (6, 170), (10, 148)], 3.2, 1.0, P, 13)
    limb(T, [(18, 180), (38, 180), (58, 174)], 2.6, 1.0, P, 14)
    L.over(T)
    for x, y, R, n, s, w in ((10, 146, 8.6, 4, 21, 0.5), (0, 166, 9.0, 4, 22, 0.0), (26, 164, 8.6, 4, 23, 0.8), (42, 156, 8.8, 4, 24, 0.3), (60, 173, 8.4, 4, 25, 0.0), (40, 182, 8.6, 4, 26, 0.7), (14, 186, 9.0, 4, 27, 0.2), (0, 204, 8.6, 4, 28, 0.9)):
        spray(L, x, y, R, n, s, MAPLE2, w)
    toads(L, [(112, 232, 2), (120, 234, 0), (188, 258, 2), (196, 259, 1)], ("#ff7a52", "#d1413e", "#fff0c8"), ("#ffeccb", "#d9b490"))
    for x, y, a, ln, c, s in ((14, 272, -1.95, 46, -0.7, 1), (24, 274, -1.40, 52, 0.8, 2), (34, 276, -0.95, 44, 0.8, 3), (80, 276, -2.0, 34, -0.7, 5), (90, 276, -1.15, 38, 0.8, 6), (158, 276, -1.2, 30, 0.8, 7), (148, 276, -2.0, 26, -0.7, 8)):
        frond(L, x, y, a, ln, ("#ffa45a", "#dd6a40", "#8f3a3a"), c, 0.24, s)
    T = Layer()
    limb(T, [(506, 104), (470, 62), (424, 30), (372, 20), (320, 6), (288, 8)], 10.0, 1.2, P, 2)
    limb(T, [(470, 62), (440, 84), (404, 88), (380, 104)], 4.0, 1.0, P, 3)
    limb(T, [(424, 30), (390, 52), (352, 56)], 3.6, 1.0, P, 4)
    limb(T, [(440, 40), (452, 14), (446, -8)], 3.6, 1.6, P, 5)
    twig(T, [(404, 88), (402, 106), (410, 120)], P, 2)
    twig(T, [(352, 14), (340, 30), (328, 38)], P, 2)
    twig(T, [(388, 24), (380, 6), (366, -2)], P, 2)
    L.over(T)
    for x, y, R, n, s, w in ((288, 8, 9.0, 4, 1, 0.4), (316, 8, 9.0, 4, 2, 0.0), (344, 12, 8.6, 3, 3, 0.8), (326, 38, 8.8, 4, 4, 0.3), (372, 20, 9.2, 4, 5, 0.0), (352, 56, 9.4, 4, 6, 0.9), (386, 52, 8.8, 4, 7, 0.0), (402, 22, 9.0, 4, 8, 0.5), (378, 104, 9.4, 4, 9, 0.6),
                             (411, 122, 9.4, 4, 10, 0.2), (406, 88, 8.8, 4, 11, 0.0), (438, 84, 9.0, 4, 12, 0.6), (446, 10, 9.6, 4, 13, 0.2), (470, 28, 9.0, 4, 14, 0.7), (430, 44, 8.6, 3, 15, 0.9), (472, 92, 9.4, 4, 16, 0.0), (366, 0, 8.6, 4, 17, 0.6), (370, 62, 8.2, 3, 18, 0.2), (424, 98, 8.2, 3, 19, 0.8)):
        spray(L, x, y, R, n, s, MAPLE2, w)
    rng = np.random.default_rng(8)
    for x, y in ((236, 92), (206, 158), (300, 86), (272, 176), (180, 84), (118, 152), (334, 236), (420, 176), (246, 38), (186, 200), (150, 60), (96, 128), (352, 252)):
        maple(L, x, y, rng.uniform(3.8, 5.2), rng.uniform(0, 6.28), int(rng.integers(1, 4)), MAPLE2, False)
    return L


MAPLE2 = ("#ffd58a", "#ffad58", "#f77c43", "#d9503f", "#a3343f", "#6a2238")


def winter_lake(P=FROST):
    L = Layer()
    sky(L, (34, 64, 92, 116), P["sky"], 5, 70, 43, 7)
    moon_on(L, 128.5, 92.5, 24, P, (5, 11), marks=False)
    billow(L, 66, 52, 108, 26, P, 3, 13)
    billow(L, 236, 40, 74, 16, P, 6, 10)
    cloud(L, 206, 66, 84, P, 4, 5)
    cloud(L, 190, 98, 60, P, 9, 4)
    s = ("#fff3f0", "#d3e4fc", "#a6c6f2")
    rock = np.zeros((H, W), bool)
    r = ("#86aae4", "#6a92d4", "#537cc2")
    f = ("#f6eef4", "#cadefa", "#b0ccf4")
    for x, y, a, b, k, c, z, j in ((40, 98, 0.5, 0.55, 3, f, 0.1, 3.0), (214, 98, 0.5, 0.5, 4, f, 0.1, 3.0), (286, 66, 0.62, 0.6, 5, s, 0.30, 3.4), (424, 46, 0.62, 0.5, 6, s, 0.30, 3.4), (352, 22, 0.72, 0.68, 7, s, 0.45, 4.0)):
        t = crag(L, x, y, a, b, r, k, 180, j, 3.1, snow=c, rocks=z, smooth=7 if k == 7 else 5)
        chisel(L, x, y, face(t, 170), 620 if k == 7 else 300, k, (3, 9), "#3b64ae", "#ffffff", (0.20, 0.45), 0.45)
        rock |= face(t)
    veil(L, 104, 152, "#c3dbfa", 4, 9, 4, mask=rock, last=0.8)
    shore = hill(L, [(0, 136), (120, 144), (240, 150), (340, 146), (480, 136)], ("#6f9cdc", "#93b9ea"), None, 2.0, 30, 11, trees=(60, 1.4, 3.0))
    pines(L, 208, 480, shore + 6, (6, 15), 46, ("#3f6bb0", "#5b88cc"), 7, ("#e9f3ff", "#b7d2f4"))
    lake(L, 156, P, 3, 50, 0.40)
    n = noise2(26, 5, 3, 0.55, 3.4, 0.55)
    n = n + noise2(7, 15, 2, 0.5, 2.6, 0.6) * 0.28
    L.put((YY > 162) & (n > 0.95), "#93c0f0")
    L.put((YY > 162) & (n > 1.45), "#b5d8f8")
    L.put((YY > 162) & (n < -1.1), "#659cdd")
    ripples(L, 160, 262, 46, P["water"][1], 13, 6, 30)
    ripples(L, 160, 262, 24, P["water"][2], 18, 8, 30)
    for q in ([(196, 212), (240, 209), (276, 217), (330, 211), (372, 220)], [(276, 217), (292, 230), (326, 238), (356, 252)], [(330, 211), (346, 202), (382, 200)], [(240, 209), (234, 222), (252, 236)], [(292, 230), (270, 240), (262, 256)], [(326, 238), (352, 236), (380, 244)], [(210, 184), (244, 181), (270, 186)]):
        c = catmull(q, 200)
        for i in range(199):
            line(L, tuple(c[i]), tuple(c[i + 1]), "#cfeafe")
    bank = hill(L, [(0, 116), (60, 130), (118, 145), (160, 157), (190, 164), (206, 172), (480, 300)], ("#eef5ff", "#cfe1f8"), None, 1.6, 22, 12, edge=False, bottom=168)
    q = np.round(bank + 7 + noise1(W, 24, 3, 3) * 3)
    L.put((YY >= q[None]) & (YY < (q + 2)[None]) & (YY < 168) & (YY >= bank[None]), "#cfe1f8")
    L.put((YY >= 161) & (YY < 168) & (YY >= (bank + 3)[None]), "#cfe1f8")
    L.put((YY >= 166) & (YY < 168) & (YY >= bank[None]), "#8fb6e8")
    wood = ("#335f96", "#4a7db6")
    white = ("#ffffff", "#cfe1f8")
    for x, y, h, k in ((8, 126, 44, 1), (26, 130, 56, 2), (44, 134, 38, 3), (62, 138, 48, 4), (80, 141, 32, 5), (18, 140, 30, 10), (54, 148, 26, 11), (142, 158, 34, 8), (156, 162, 22, 9), (166, 164, 16, 12)):
        conifer(L, x, y, h, wood, white, k)
    smoke(L, 115, 140, 58, "#ffffff", 3, 16)
    cabin(L, 110, 159, ("#ffffff", "#cfe1f8", "#5a86c4"), ("#a8705c", "#80503f" , "#52343a"), ("#fff0a0", "#ffc162"), "#3e2630")
    for k, x in enumerate((88, 92, 130, 134)):
        L.put(rect(x, 155, x + 1, 160), "#80503f")
        L.px(x, 154, "#ffffff")
    bar(L, 86, 95, 157, "#a8705c")
    bar(L, 128, 137, 157, "#a8705c")
    for x in (102, 119):
        shine(L, x, 169, 200, 5, "#ffe3a3", x)
    b = P["bark"]
    T = Layer()
    stone = ("#3f6096", "#5c82b8", "#86abd8", "#c9e0f6")
    boulder(T, 112, 238, 56, 32, stone, 31, SNOW[0:2], 7)
    top = ground(T, [(0, 200), (44, 206), (96, 218), (150, 236), (204, 250), (262, 264), (300, 280), (480, 310)], (SNOW[2], SNOW[1], SNOW[0], "#ffffff"), 9, 2.0, 26)
    m = YY >= top[None]
    q = np.round(top + 12 + noise1(W, 30, 4, 3) * 5)
    T.put(m & (YY >= q[None]) & (YY < (q + 3)[None]), SNOW[2])
    q = np.round(top + 30 + noise1(W, 34, 6, 3) * 7)
    T.put(m & (YY >= q[None]), SNOW[2])
    T.put(m & (YY >= (q + 14 + noise1(W, 22, 7, 3) * 4)[None]), mix(SNOW[2], SNOW[3], 0.45))
    needle = ("#17385f", "#24547f", "#3b7a9e")
    cap = ("#ffffff", "#c6dcf6")
    fir(T, 24, 246, 112, needle, cap, 3, 7, 0.50)
    heap(T, 26, 252, 70, 9, (SNOW[0], SNOW[1]), 4)
    fir(T, 66, 256, 58, needle, cap, 5, 5, 0.54)
    heap(T, 66, 261, 50, 7, (SNOW[0], SNOW[1]), 5)
    fir(T, 178, 254, 36, needle, cap, 2, 4, 0.60)
    heap(T, 178, 258, 40, 6, (SNOW[0], SNOW[1]), 2)
    fir(T, 6, 272, 50, needle, cap, 6, 5, 0.56)
    heap(T, 10, 274, 60, 8, (SNOW[0], SNOW[2]), 1)
    heap(T, 112, 248, 66, 7, (SNOW[0], SNOW[1]), 3)
    L.over(T)
    for x, y, h, k in ((146, 246, 26, 1), (214, 266, 20, 4), (92, 262, 22, 5)):
        rng = np.random.default_rng(k)
        for i in range(6):
            d = (i - 2.5) * 5 + rng.uniform(-2, 2)
            p = [(x + d * 0.15, y), (x + d * 0.7, y - h * 0.5), (x + d * 1.3, y - h * rng.uniform(0.75, 1.0))]
            stroke(L, p, "#3a4f7c")
            c = catmull(p, 40)
            for j in (18, 27, 34):
                e = (c[j][0] + rng.choice([-1, 1]) * rng.uniform(3, 6), c[j][1] - rng.uniform(3, 6))
                line(L, c[j], e, "#5673a8")
                L.px(e[0], e[1], "#ffffff")
            L.px(c[-1][0], c[-1][1], "#ffffff")
    T = Layer()
    for c, z, q, k in (([(500, 6), (462, 12), (426, 26), (398, 48)], 20, 4.2, 1), ([(500, 46), (456, 58), (420, 76), (392, 98)], 24, 4.6, 2), ([(500, 104), (470, 112), (440, 126), (418, 144)], 20, 4.2, 3), ([(500, 152), (460, 164), (424, 182), (398, 206)], 24, 4.6, 4), ([(500, 212), (472, 220), (446, 234), (428, 250)], 20, 4.2, 5)):
        bough(T, c, needle, cap, z, k, q)
    L.over(T)
    rng = np.random.default_rng(6)
    for _ in range(90):
        x, y = rng.uniform(4, 476), rng.uniform(6, 262)
        L.put(rect(round(x), round(y), round(x) + (2 if rng.random() < 0.30 else 1), round(y) + (2 if rng.random() < 0.30 else 1)), "#ffffff")
    return L


def mako(P=DEEP):
    L = Layer()
    sky(L, (54, 104, 142), P["sky"], 5, 40, 3)
    stars(L, 64, 5, "#ffffff", 128, lambda x, y: (x - 46) ** 2 + (y - 62) ** 2 < 42**2)
    billow(L, 98, 92, 58, 15, P, 5, 9)
    moon_on(L, 46.5, 62.5, 26, P, (5, 10), seed=6)
    cloud(L, 26, 82, 58, P, 3, 4)
    cloud(L, 66, 26, 54, P, 8, 4)
    far = ("#79a9da", "#6798cd", "#5586bd")
    for x, y, a, b, s in ((66, 112, 0.62, 0.6, 5), (14, 118, 0.6, 0.62, 8)):
        t = crag(L, x, y, a, b, far, s, 200, 2.4, 3.0, streak=("#dcefff", 0.95), cap=3)
        chisel(L, x, y, face(t, 190), 170, s, (2, 6), "#23487c", "#ffffff", (0.16, 0.16))
    veil(L, 130, 172, "#86b4e0", 4, 12, 3, last=0.75)
    t = crag(L, 146, 40, 1.05, 0.6, ("#3b6cab", "#2b5792", "#1e4478"), 48, 200, 4.0, 2.8, light=0.55, streak=("#d6edff", 0.85), smooth=7, cap=1.6, least=5, slim=1.8)
    chisel(L, 146, 40, face(t, 190), 330, 5, (3, 10), "#0c2247", "#bfe0ff", (0.24, 0.13))
    cloud(L, 40, 164, 70, dict(P, cloud=("#8cbbe6", "#b9dcf8")), 11, 4)
    shore = hill(L, [(0, 170), (40, 175), (90, 171), (150, 167)], ("#2a5690", "#3f70ab"), None, 1.8, 20, 31, trees=(24, 1.4, 2.8))
    pines(L, 0, 104, shore + 6, (7, 17), 18, ("#153662", "#235088"), 3)
    pines(L, 122, 150, shore + 9, (14, 28), 6, ("#0f2a50", "#1c4373"), 5)
    foam = ("#ffffff", "#cfeaff", "#93c8f5")
    falls(L, [(127, 100), (124, 112), (123, 126), (117, 143), (116, 158), (113, 180)], 2, 7, foam, 4, stones=3)
    lake(L, 180, P, 2, 34, 0.42)
    ripples(L, 182, 236, 22, "#2f73b4", 21, 5, 18)
    ripples(L, 186, 236, 14, P["water"][1], 3, 4, 14)
    ripples(L, 184, 236, 14, P["water"][2], 8, 5, 18)
    glade(L, 46, 183, 226, 9, 17, dict(P, water=("#1f5a94", "#6cc2f5", "#17477a"), moon=("#eaf7ff", "#a9dcfb")), 5)
    shine(L, 113, 182, 206, 5, "#cdeaff", 3)
    farfin(L, 84, 200, ("#78b2e6", "#102f5a"), ("#8fd0fb", "#3f8ac8"))
    b = P["bark"]
    T = Layer()
    stone = ("#0f2140", "#1d3a66", "#2f5a93", "#7fb2e4")
    boulder(T, 134, 226, 50, 26, stone, 7, MOSS[1:3], 3)
    boulder(T, 12, 222, 44, 22, stone, 3, MOSS[1:3], 2.6)
    top = ground(T, [(0, 218), (24, 224), (50, 233), (78, 239), (106, 235), (150, 224)], (b[0], "#13294c", "#1c3c68", MOSS[2]), 6, 1.6, 14)
    boulder(T, 96, 240, 26, 9, stone, 9, MOSS[2:4], 1.6)
    grain(T, T.on, 200, 3, "#081428", "#bfe0ff", (0.28, 0.13))
    for x, w, n, h, s in ((12, 34, 34, 15, 7), (48, 28, 20, 11, 8), (112, 24, 18, 11, 3), (140, 22, 18, 13, 4)):
        grass(T, x, top[int(x)] + 6, w, n, h, MOSS[0:4], s)
    reeds(T, 128, 238, 18, 8, 30, (MOSS[1], MOSS[2], "#6d5a78", "#43385c"), 5)
    L.over(T)
    for x, y, h, d, s in ((14, 240, 36, 8, 1), (24, 242, 26, 10, 2), (6, 241, 25, -6, 3), (72, 243, 18, 8, 4)):
        bluebell(L, x, y, h, d, s, MOSS[1], BELLS)
    for x, y, r, q in ((40, 231, 4.8, 0.3), (50, 235, 4.4, 1.1), (142, 232, 4.8, 0.6), (118, 236, 4.4, 0.2)):
        sakura(L, x, y, r, q, 0, pink=WHITE)
    flies(L, [(34, 208), (60, 220), (100, 222), (138, 200), (16, 200)], "#fff6c4", "#ffe58a")
    T = Layer()
    limb(T, [(160, 34), (136, 21), (110, 18), (84, 24), (66, 20)], 4.2, 1.0, P, 2)
    limb(T, [(138, 22), (122, 40), (106, 46)], 2.4, 1.0, P, 3)
    limb(T, [(116, 18), (98, 6), (78, 4)], 2.2, 1.0, P, 4)
    L.over(T)
    leaf = ("#7fe0ac", "#4bb98e", "#2b8a7a", "#1a5f62")
    for q, n, s in (([(150, 27), (110, 18), (84, 24), (62, 20)], 60, 1), ([(136, 26), (122, 40), (102, 47)], 36, 2), ([(110, 14), (98, 6), (74, 4)], 32, 3)):
        leafy(L, q, leaf, b[1], n, s, 4.2)
    return L


def spring(P=SPRING):
    L = Layer()
    sky(L, (62, 112, 146), P["sky"], 5, 40, 13)
    billow(L, 38, 70, 76, 30, P, 3, 12)
    billow(L, 16, 112, 44, 13, P, 14, 8)
    cloud(L, 40, 26, 46, P, 7, 4)
    t = crag(L, 88, 120, 0.50, 0.50, ("#b4cdf2", "#98b8e8", "#7fa3dc"), 5, 200, 2.0, 2.8, wob=0.08, smooth=7)
    chisel(L, 88, 120, face(t, 180), 200, 7, (3, 8), "#4f78bd", "#ffffff", (0.22, 0.26))
    m = snowcap(L, t, 88, 120, 27, ("#ffffff", "#dce9fc"), 9, 0.26)
    chisel(L, 88, 120, m, 34, 8, (3, 7), "#7fa3dc", "#ffffff", (0.26, 0.30))
    hill(L, [(0, 158), (50, 162), (100, 158), (150, 150)], ("#7fbfc0", "#a5d8d4"), 172, 2.0, 24, 21, trees=(34, 1.2, 2.4))
    top = hill(L, [(0, 156), (36, 162), (80, 172), (116, 168), (150, 160)], P["hills"][2], None, 1.8, 22, 25)
    pagoda(L, 27, 168, 5, 12, ("#5f7096", "#43517a"), ("#ff9d8f", "#e2655f", "#a8434f"), ("#c4e8f8", 0.10))
    forest(L, top, ("#a9e09a", "#79c98a", "#52aa7e", "#33866d"), 4, (2.6, 4.8), 4, drop=4.4, gap=1.15)
    rng = np.random.default_rng(3)
    for x, n in ((8, 4), (46, 4), (66, 5), (90, 6), (114, 6), (134, 4)):
        for _ in range(n):
            q = rng.uniform(2.2, 4.4)
            u, v = x + rng.normal() * 6, min(178.0, top[int(x)] + rng.uniform(2, 11)) - q * 0.2
            k = int(rng.integers(1, 3))
            spot(L, u, v, q, q * 0.9, PINK[k + 1], 181)
            spot(L, u + q * 0.7, v + q * 0.2, q * 0.7, q * 0.7, PINK[k + 1], 181)
            spot(L, u - q * 0.2, v - q * 0.35, q * 0.95, q * 0.72, PINK[k], 181)
            spot(L, u - q * 0.4, v - q * 0.55, q * 0.45, q * 0.32, PINK[k - 1], 181)
    lake(L, 181, P, 4, 34, 0.46)
    ripples(L, 183, 236, 22, "#5cc0d6", 23, 5, 18)
    ripples(L, 186, 236, 16, P["water"][1], 13, 4, 16)
    ripples(L, 184, 236, 12, P["water"][2], 18, 5, 18)
    T = Layer()
    stone = ("#4a5a78", "#6d80a0", "#9bb0c9", "#dbe8f2")
    boulder(T, 20, 222, 50, 24, stone, 11, GREEN[1:3], 3.4)
    top = ground(T, [(0, 210), (30, 219), (66, 226), (100, 235), (150, 248)], ("#1f5f50", "#2e7d5c", "#46a06a", GREEN[0]), 7, 1.8, 14)
    boulder(T, 104, 240, 30, 12, stone, 13, GREEN[1:3], 2)
    grain(T, T.on, 150, 3, "#12402f", "#ffffff", (0.18, 0.14))
    lantern(T, 63, 229, stone, GREEN[1:3], ("#fff3bf", "#ffcf7a"))
    for x, w, n, h, s in ((8, 22, 22, 15, 1), (80, 26, 22, 11, 2), (52, 16, 12, 10, 4), (120, 20, 14, 9, 5)):
        grass(T, x, top[int(x)] + 5, w, n, h, GREEN[0:4], s)
    grass(T, 44, 242, 70, 40, 13, GREEN[0:4], 3)
    L.over(T)
    for x, y, R, n, s in ((12, 220, 6.8, 4, 1), (32, 232, 7.0, 4, 2), (90, 236, 5.8, 3, 3)):
        bush(L, x, y + 4, R * 1.6, GREEN[1:5], s)
        posy(L, x, y, R, n, s, P)
    for x, y, r, q in ((52, 236, 4.2, 0.3), (74, 238, 4.4, 1.1)):
        sakura(L, x, y, r, q, 0, pink=WHITE)
    pads(L, [(100, 219, 5), (112, 224, 6), (88, 214, 4), (122, 214, 4)], ("#8fdc8a", "#4fae7c"), (PINK[1], PINK[3]))
    T = Layer()
    limb(T, [(151, 262), (147, 214), (154, 168), (147, 122), (151, 76), (142, 34), (146, -10)], 10.5, 5.4, P, 2)
    limb(T, [(145, 82), (126, 60), (100, 54), (76, 42)], 4.0, 1.0, P, 3)
    limb(T, [(141, 40), (120, 20), (94, 16), (70, 8)], 3.4, 1.0, P, 4)
    limb(T, [(146, 128), (130, 114), (114, 112), (104, 104)], 3.0, 1.0, P, 5)
    twig(T, [(104, 55), (98, 68), (99, 82)], P, 2)
    L.over(T)
    for q, n, s in (([(145, 82), (126, 60), (100, 54), (72, 41)], 18, 1), ([(141, 40), (120, 20), (94, 16), (66, 7)], 18, 2), ([(146, 128), (130, 114), (114, 112), (100, 103)], 11, 3)):
        sprigs(L, q, P, n, s, spread=4.0)
    for x, y, R, n, s in ((74, 41, 7.0, 4, 11), (98, 53, 6.6, 4, 12), (124, 60, 6.4, 3, 13), (68, 8, 7.0, 4, 14), (95, 16, 6.8, 4, 15), (121, 20, 6.6, 4, 16), (99, 86, 6.8, 4, 17), (102, 104, 6.4, 4, 18), (124, 113, 5.8, 3, 19), (142, 12, 6.0, 3, 20), (142, 58, 5.8, 3, 21)):
        posy(L, x, y, R, n, s, P)
    tiny(L, [(144, 150, 2.3, 1), (146, 186, 2.3, 0), (143, 100, 2.7, 0)])
    drift(L, 18, 7, lambda x, y: (x > 56 and y < 122) or (x < 80 and y > 196) or x > 130)
    rng = np.random.default_rng(12)
    for _ in range(14):
        x, y = rng.uniform(70, 134), rng.uniform(188, 232)
        k = int(rng.integers(0, 3))
        bar(L, round(x), round(x) + 3, y, PINK[k])
        L.px(round(x) + 1, y + 1, PINK[k + 1])
    return L


def ember(P=EMBER):
    L = Layer()
    sky(L, (46, 88, 122, 148), P["sky"], 5, 40, 23, 8)
    moon_on(L, 100.5, 108.5, 29, P, (5, 11), marks=False)
    billow(L, 118, 62, 58, 17, P, 4, 10)
    cloud(L, 122, 94, 56, P, 6, 4)
    cloud(L, 70, 126, 60, P, 7, 4)
    birds(L, [(56, 104, 0), (64, 99, 1), (72, 104, 0), (49, 110, 3), (80, 110, 3)], "#6b4a7a")
    t = hill(L, [(0, 152), (36, 148), (80, 157), (116, 153), (150, 145)], P["hills"][0], 166, 2.2, 26, 33, trees=(36, 1.0, 2.2))
    grain(L, face(t, 180) & (YY < (t + 12)[None]), 120, 3, "#4a2f74", "#ffb8a8", (0.16, 0.12), 0.35)
    base = hill(L, [(0, 162), (50, 169), (100, 165), (150, 160)], P["hills"][1], None, 1.8, 22, 36, trees=(36, 1.0, 2.2))
    top = base + 7
    ys = np.arange(H, dtype=float)
    q = catmull([(70, 172), (76, 177), (90, 182), (99, 189), (92, 199), (72, 209), (64, 221), (84, 236), (104, 250)], 400)
    mid = np.interp(ys, np.maximum.accumulate(q[:, 1]), q[:, 0])
    g = np.clip((ys - 174) / 66, 0, 1)
    wid = 2.4 + 6 * g + 20 * g**1.6
    L.put(YY >= (top - 1)[None], WOODS[1])
    L.put(YY >= (top + 9)[None], WOODS[5])

    def bank(x, y, pad=3.6):
        i = int(np.clip(y + 3, 0, H - 1))
        return (abs(x - mid[i]) > wid[i] + pad or y < 172) and not (108 < x and 192 < y < 206)

    for k, (d, r) in enumerate(((0, (2.2, 3.8)), (9, (2.6, 4.4)), (20, (3.2, 5.2)), (33, (3.8, 6.0)), (48, (4.4, 6.8)))):
        forest(L, top + d, WOODS[k : k + 3], 40 + k, r, 3, drop=4.6 + k, gap=0.98, keep=bank)
    rng = np.random.default_rng(9)
    for i in range(150):
        x, y = rng.uniform(0, W), rng.uniform(178, 238)
        if bank(x, y, 6):
            L.px(x, y, WOODS[int(np.clip((y - 178) / 15, 0, 4))] if rng.random() < 0.6 else "#ffc06a")
    m = (np.abs(XX + 0.5 - mid[:, None]) < np.round(wid)[:, None]) & (YY >= 174)
    L.put(m, P["water"][0])
    rng = np.random.default_rng(4)
    for y in range(175, H):
        w = wid[y]
        for c, k, z in ((P["water"][2], 0.75, (0.5, 0.98)), (P["water"][1], 0.85, (0.35, 0.72)), (P["moon"][0], 0.60, (0.14, 0.40))):
            if rng.random() < k and y % (1 + int(g[y] * 2.2)) == 0:
                u = mid[y] - w * 0.12 + rng.uniform(-0.12, 0.12) * w
                h = w * rng.uniform(*z)
                if c == P["water"][2]:
                    for sg in (-1, 1):
                        v = mid[y] + sg * w * rng.uniform(0.55, 0.9)
                        L.put(rect(round(v - w * 0.22), y, round(v + w * 0.22), y + 1) & m, c)
                else:
                    L.put(rect(round(u - h), y, round(u + h), y + 1) & m, c)
    e = np.zeros_like(m)
    for o in (1, -1):
        e |= np.roll(m, o, 1)
    L.put(e & ~m & (YY >= 177), WOODS[7])
    pine = ("#2c4a63", "#447085")
    for x, y, h, k in ((46, 192, 24, 1), (56, 199, 30, 2), (34, 188, 18, 3), (112, 190, 18, 4), (145, 192, 30, 5), (42, 216, 32, 6)):
        conifer(L, x, y, h, pine, None, k)
    bridge(L, 99, 194, 13, 5, ("#3a1b33", "#e39a62", "#4a2138"))
    edge = noise1(W, 9, 5, 3) * 1.4
    bow = np.abs(np.arange(W) - 131) ** 2
    lawn = (np.abs(XX - 131) < 23) & (YY >= (192 + bow / 110 + edge)[None]) & (YY < (205 - bow / 130 + edge * 0.6)[None])
    L.put(lawn, "#f9a654")
    grain(L, lawn, 90, 7, "#d9693f", "#ffe08a", (0.45, 0.55), 0.6)
    smoke(L, 135, 180, 52, "#fff2e4", 3, 9)
    cabin(L, 130, 199, ("#7a3a5a", "#59284a", "#3a1b38"), ("#ffbf85", "#d98a5c", "#94544a"), ("#fff6b8", "#ffd06a"), "#5a2a34")
    rng = np.random.default_rng(11)
    for x in range(108, 154, 4):
        r = rng.uniform(2.6, 4.0)
        u, v, k = x + rng.uniform(-1, 1), 206.5 - (x - 131) ** 2 / 150 + rng.uniform(-0.6, 1.4), int(rng.integers(3, 5))
        spot(L, u, v, r, r * 0.86, WOODS[k + 1])
        spot(L, u - r * 0.24, v - r * 0.36, r * 0.80, r * 0.62, WOODS[k])
    b = P["bark"]
    T = Layer()
    stone = ("#3c2140", "#5e3650", "#935a64", "#f0a88a")
    boulder(T, 128, 232, 52, 22, stone, 24, RUST[1:3], 2.8)
    top = ground(T, [(0, 222), (30, 230), (58, 237), (92, 242), (118, 234), (150, 226)], (b[0], b[1], b[2], RUST[2]), 9, 1.8, 14)
    grain(T, T.on, 180, 3, "#1c0c18", "#ffcaa0", (0.26, 0.15))
    for x, w, n, h, s in ((40, 24, 20, 11, 1), (112, 22, 18, 10, 2), (142, 20, 18, 12, 3)):
        grass(T, x, top[int(x)] + 5, w, n, h, RUST[0:4], s)
    L.over(T)
    toads(L, [(122, 238, 2), (130, 239, 0)], ("#ff7a52", "#d1413e", "#fff0c8"), ("#ffeccb", "#d9b490"))
    T = Layer()
    limb(T, [(3, 262), (9, 212), (0, 166), (6, 120), (1, 74), (11, 32), (3, -10)], 11.0, 5.6, P, 2)
    limb(T, [(9, 80), (30, 58), (58, 54), (82, 42)], 4.2, 1.0, P, 3)
    limb(T, [(12, 40), (34, 20), (64, 16), (96, 8), (118, 12)], 3.8, 1.0, P, 4)
    limb(T, [(9, 128), (26, 114), (42, 110)], 3.0, 1.0, P, 5)
    twig(T, [(54, 54), (62, 66), (60, 78)], P, 2)
    twig(T, [(92, 10), (104, 22), (108, 34)], P, 2)
    L.over(T)
    for x, y, R, n, s, w in ((118, 12, 8.4, 4, 1, 0.4), (94, 9, 8.2, 4, 2, 0.0), (108, 34, 8.4, 4, 3, 0.8), (68, 15, 8.4, 4, 4, 0.3), (40, 18, 8.0, 4, 5, 0.0), (82, 42, 8.6, 4, 6, 0.9), (58, 54, 8.2, 4, 7, 0.0), (60, 79, 8.4, 4, 8, 0.5), (34, 56, 8.0, 3, 9, 0.6), (43, 110, 8.4, 4, 10, 0.2), (18, 10, 7.8, 3, 11, 0.7), (24, 118, 7.8, 3, 12, 0.5), (12, 62, 7.8, 3, 13, 0.1)):
        spray(L, x, y, R, n, s, MAPLE2, w)
    for x, y, a, ln, c, s in ((18, 246, -1.9, 32, -0.7, 1), (26, 248, -1.2, 36, 0.8, 2), (58, 248, -1.9, 24, -0.7, 5), (64, 248, -1.1, 24, 0.8, 6)):
        frond(L, x, y, a, ln, ("#ffa45a", "#dd6a40", "#8f3a3a"), c, 0.24, s)
    rng = np.random.default_rng(8)
    for x, y in ((74, 88), (136, 78), (50, 138), (128, 142), (30, 152), (142, 122), (84, 222)):
        maple(L, x, y, rng.uniform(3.6, 4.6), rng.uniform(0, 6.28), int(rng.integers(1, 4)), MAPLE2, False)
    return L


def frost(P=FROST):
    L = Layer()
    sky(L, (42, 80, 112, 136), P["sky"], 5, 40, 43, 7)
    moon_on(L, 108.5, 100.5, 24, P, (5, 11), marks=False)
    billow(L, 40, 50, 66, 21, P, 3, 11)
    cloud(L, 122, 116, 44, P, 4, 4)
    cloud(L, 78, 74, 40, P, 6, 3)
    s = ("#fff3f0", "#d3e4fc", "#a6c6f2")
    r = ("#86aae4", "#6a92d4", "#537cc2")
    rock = np.zeros((H, W), bool)
    for x, y, a, b, k, c, z, j in ((122, 130, 0.52, 0.5, 4, ("#f6eef4", "#cadefa", "#b0ccf4"), -9, 2.4), (38, 88, 0.86, 0.74, 7, s, 0.40, 3.2)):
        t = crag(L, x, y, a, b, r, k, 190, j, 2.9, snow=c, rocks=z, smooth=7 if k == 7 else 5, least=20)
        chisel(L, x, y, face(t, 180), 300 if k == 7 else 120, k, (3, 8), "#3b64ae", "#ffffff", (0.20, 0.45), 0.45)
        rock |= face(t)
    veil(L, 138, 172, "#c3dbfa", 4, 9, 3, mask=rock, last=0.8)
    shore = hill(L, [(0, 156), (50, 160), (100, 158), (150, 152)], ("#6f9cdc", "#93b9ea"), None, 1.8, 22, 11, trees=(26, 1.4, 2.8))
    pines(L, 66, 150, shore + 7, (7, 17), 16, ("#3f6bb0", "#5b88cc"), 7, ("#e9f3ff", "#b7d2f4"))
    lake(L, 169, P, 3, 40, 0.40)
    n = noise2(18, 5, 3, 0.55, 3.0, 0.55)
    L.put((YY > 174) & (n > 0.95), "#93c0f0")
    L.put((YY > 174) & (n > 1.45), "#b5d8f8")
    L.put((YY > 174) & (n < -1.1), "#659cdd")
    ripples(L, 173, 236, 18, P["water"][1], 13, 5, 18)
    ripples(L, 173, 236, 10, P["water"][2], 18, 6, 20)
    for q in ([(72, 200), (92, 197), (112, 203), (146, 198)], [(112, 203), (120, 214), (142, 220)], [(92, 197), (86, 208), (96, 218)]):
        c = catmull(q, 200)
        for i in range(199):
            line(L, tuple(c[i]), tuple(c[i + 1]), "#cfeafe")
    bank = hill(L, [(0, 148), (30, 153), (56, 162), (76, 172), (92, 184), (150, 260)], ("#eef5ff", "#cfe1f8"), None, 1.2, 18, 12, edge=False, bottom=181)
    q = np.round(bank + 6 + noise1(W, 18, 3, 3) * 2)
    L.put((YY >= q[None]) & (YY < (q + 2)[None]) & (YY < 181) & (YY >= bank[None]), "#cfe1f8")
    L.put((YY >= 175) & (YY < 181) & (YY >= (bank + 3)[None]), "#cfe1f8")
    L.put((YY >= 179) & (YY < 181) & (YY >= bank[None]), "#8fb6e8")
    wood = ("#335f96", "#4a7db6")
    white = ("#ffffff", "#cfe1f8")
    for x, y, h, k in ((4, 160, 44, 1), (16, 158, 34, 2), (62, 170, 30, 4), (72, 175, 20, 5)):
        conifer(L, x, y, h, wood, white, k)
    smoke(L, 43, 155, 50, "#ffffff", 3, 12)
    cabin(L, 38, 173, ("#ffffff", "#cfe1f8", "#5a86c4"), ("#a8705c", "#80503f", "#52343a"), ("#fff0a0", "#ffc162"), "#3e2630")
    for x in (30, 47):
        shine(L, x, 182, 208, 5, "#ffe3a3", x)
    T = Layer()
    needle = ("#17385f", "#24547f", "#3b7a9e")
    cap = ("#ffffff", "#c6dcf6")
    top = ground(T, [(0, 214), (36, 212), (74, 216), (108, 214), (150, 206)], (SNOW[2], SNOW[1], SNOW[0], "#ffffff"), 9, 1.6, 20)
    m = YY >= top[None]
    q = np.round(top + 9 + noise1(W, 24, 4, 3) * 4)
    T.put(m & (YY >= q[None]) & (YY < (q + 3)[None]), SNOW[2])
    q = np.round(top + 19 + noise1(W, 28, 6, 3) * 4)
    T.put(m & (YY >= q[None]), SNOW[2])
    fir(T, 128, 232, 84, needle, cap, 3, 6, 0.52)
    heap(T, 128, 237, 56, 8, (SNOW[0], SNOW[1]), 4)
    fir(T, 96, 234, 40, needle, cap, 5, 4, 0.60)
    heap(T, 96, 238, 36, 6, (SNOW[0], SNOW[1]), 5)
    boulder(T, 18, 230, 34, 15, ("#3f6096", "#5c82b8", "#86abd8", "#c9e0f6"), 31, SNOW[0:2], 5)
    heap(T, 18, 237, 46, 6, (SNOW[0], SNOW[1]), 3)
    T.put((YY >= 237) & (XX < 44), SNOW[1])
    L.over(T)
    for x, y, h, k in ((44, 236, 22, 1), (68, 238, 17, 4)):
        rng = np.random.default_rng(k)
        for i in range(6):
            d = (i - 2.5) * 4.4 + rng.uniform(-2, 2)
            p = [(x + d * 0.15, y), (x + d * 0.7, y - h * 0.5), (x + d * 1.3, y - h * rng.uniform(0.75, 1.0))]
            stroke(L, p, "#3a4f7c")
            c = catmull(p, 40)
            for j in (18, 27, 34):
                e = (c[j][0] + rng.choice([-1, 1]) * rng.uniform(2, 5), c[j][1] - rng.uniform(3, 5))
                line(L, c[j], e, "#5673a8")
                L.px(e[0], e[1], "#ffffff")
            L.px(c[-1][0], c[-1][1], "#ffffff")
    T = Layer()
    for c, z, q, k in (([(166, 2), (136, 10), (108, 24), (88, 42)], 20, 4.2, 1), ([(166, 40), (144, 46), (124, 58), (110, 72)], 18, 4.0, 2)):
        bough(T, c, needle, cap, z, k, q)
    L.over(T)
    rng = np.random.default_rng(6)
    for _ in range(42):
        x, y = rng.uniform(4, 146), rng.uniform(6, 232)
        L.put(rect(round(x), round(y), round(x) + (2 if rng.random() < 0.30 else 1), round(y) + (2 if rng.random() < 0.30 else 1)), "#ffffff")
    return L


WALLPAPERS = {"graphite": graphite, "sakura": sakura_lake, "autumn": autumn_river, "winter": winter_lake}
CAPES = {"mako": mako, "sakura": spring, "autumn": ember, "winter": frost}
ART = WALLPAPERS if KIND == "wallpaper" else CAPES
for name in sys.argv[3:] or ART:
    save(ART[name](), f"{sys.argv[2]}/{KIND}-{name}.png", 1)
