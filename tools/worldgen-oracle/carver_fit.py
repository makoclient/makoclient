#!/usr/bin/env python3
"""Fits the carver model to the probe output of carver_probe.py (black-box measurement only).

The simulator carves whole probe worlds with a set of parameters and counts the blocks that differ
from the real server. Runs in CI: carver_fit.py DIR [DIR ...], each DIR holding .carved.gz files.
"""

import glob
import gzip
import itertools
import json
import math
import os
import sys

import numpy as np
from numba import njit
from scipy.optimize import minimize

MIN_Y, HEIGHT, HALF = -64, 384, 288
MULT, MASK = np.uint64(0x5DEECE66D), np.uint64((1 << 48) - 1)


@njit(cache=True)
def seed_of(v):
    return (np.uint64(v) ^ MULT) & MASK


@njit(cache=True)
def step(s):
    return (s * MULT + np.uint64(11)) & MASK


@njit(cache=True)
def flt(s):
    s = step(s)
    return s, np.float64(s >> np.uint64(24)) / 16777216.0


@njit(cache=True)
def nint(s, n):
    s = step(s)
    v = np.int64(s >> np.uint64(17))
    if n & (n - 1) == 0:
        return s, (n * v) >> 31
    while v - v % n + n - 1 >= 1 << 31:
        s = step(s)
        v = np.int64(s >> np.uint64(17))
    return s, v % n


@njit(cache=True)
def lng(s):
    s = step(s)
    a = np.int64(s >> np.uint64(16))
    if a >= 1 << 31:
        a -= 1 << 32
    s = step(s)
    b = np.int64(s >> np.uint64(16))
    if b >= 1 << 31:
        b -= 1 << 32
    return s, (a << 32) + b


@njit(cache=True)
def chunk_state(seed, cx, cz):
    s = seed_of(seed)
    s, a = lng(s)
    s, b = lng(s)
    return seed_of((a * cx) ^ (b * cz) ^ seed)


NAMES = ["kp", "dp", "pp", "ky", "dy", "yo", "r0", "ja", "jb", "wa", "thr", "xo", "q", "hj"]
START = [0.1, 0.75, 0.8, 0.2, 0.5, 0.0, 1.5, 0.75, 0.25, 1.0, 0.25, 0.5, 1.0, 1.0]


@njit(cache=True)
def carve_canyons(world, seed, prob, level, sm, th, ys, rot, df, p, order, wform, wshift, loff, half):
    kp, dp, pp, ky, dy, yo, r0, ja, jb, wa, thr, xo, q, hj = p
    w = np.ones(HEIGHT + 64)
    n = 0
    reach = half // 16 + 8
    for cx in range(-reach, reach):
        for cz in range(-reach, reach):
            s = chunk_state(seed, cx, cz)
            s, u = flt(s)
            if u > prob:
                continue
            n += 1
            s, a = nint(s, 16)
            s, b = nint(s, 16)
            x, y, z = float(cx * 16 + a), float(level), float(cz * 16 + b)
            s, u = flt(s)
            yaw = u * 2 * math.pi
            s, l = lng(s)
            t = seed_of(l)
            cur = 1.0
            for i in range(HEIGHT):
                hit = 0
                if i > 0:
                    t, hit = nint(t, sm)
                if hit == 0:
                    t, f = flt(t)
                    t, g = flt(t)
                    cur = 1.0 + wa * f * g
                    if wform == 1:
                        cur = cur * cur
                    elif wform == 2:
                        cur = 1.0 / cur
                w[i] = cur
            length = int(math.floor(112 * df)) + loff
            pit, vp, vy = rot, 0.0, 0.0
            for k in range(length):
                rh = r0 + math.sin(k * math.pi / length) * th
                rv = rh * ys
                rh *= hj
                t, u = flt(t)
                rv *= ja + jb * u
                x += math.cos(yaw) * math.cos(pit)
                y += math.sin(pit)
                z += math.sin(yaw) * math.cos(pit)
                t, a1 = flt(t)
                t, a2 = flt(t)
                t, a3 = flt(t)
                t, b1 = flt(t)
                t, b2 = flt(t)
                t, b3 = flt(t)
                if order == 1:
                    vp = vp * dp + kp * (a1 - a2) * a3
                    vy = vy * dy + ky * (b1 - b2) * b3
                pit = pit * pp + vp
                yaw = yaw + vy
                if order == 0:
                    vp = vp * dp + kp * (a1 - a2) * a3
                    vy = vy * dy + ky * (b1 - b2) * b3
                t, u = flt(t)
                if u < thr:
                    continue
                if abs(x) > half + 20 or abs(z) > half + 20:
                    continue
                for bx in range(int(math.floor(x - rh)) - 1, int(math.floor(x + rh)) + 2):
                    ex = (bx + xo - x) / rh
                    if bx < -half or bx >= half or ex * ex >= 1:
                        continue
                    for bz in range(int(math.floor(z - rh)) - 1, int(math.floor(z + rh)) + 2):
                        ez = (bz + xo - z) / rh
                        if bz < -half or bz >= half or ex * ex + ez * ez >= 1:
                            continue
                        for by in range(int(math.floor(y - rv)) - 2, int(math.floor(y + rv)) + 3):
                            i = by - MIN_Y
                            if i < 0 or i >= HEIGHT:
                                continue
                            ey = (by + yo - y) / rv
                            j = min(max(i + wshift, 0), HEIGHT - 1)
                            if (ex * ex + ez * ez) * w[j] + ey * ey * q < 1:
                                world[bx + half, i, bz + half] = 1
    return n


@njit(cache=True)
def differ(a, b, lo, hi):
    miss = extra = common = 0
    for x in range(a.shape[0]):
        for y in range(lo, hi):
            for z in range(a.shape[2]):
                if a[x, y, z]:
                    if b[x, y, z]:
                        common += 1
                    else:
                        miss += 1
                elif b[x, y, z]:
                    extra += 1
    return miss, extra, common


def load(path):
    with gzip.open(path) as f:
        head = json.loads(f.readline())
        rows = np.frombuffer(f.read(), dtype="<i2").reshape(-1, 4)
    return head, rows


class Canyons:
    def __init__(self, files, names):
        self.items = []
        for path in files:
            head, rows = load(path)
            if head["probe"] not in names:
                continue
            half = head["spec"].get("radius", 10) * 16
            real = np.zeros((2 * half, HEIGHT, 2 * half), np.uint8)
            real[rows[:, 0] + half, rows[:, 1] + 64, rows[:, 2] + half] = 1
            for i, carver in enumerate(head["spec"]["carvers"]):
                c = carver["set"]
                sh = c["shape"]
                level = c["y"]["absolute"]
                others = [d["set"]["y"]["absolute"] for d in head["spec"]["carvers"]]
                lo = max([MIN_Y] + [(level + o) // 2 for o in others if o < level]) + 64
                hi = min([MIN_Y + HEIGHT] + [(level + o) // 2 for o in others if o > level]) + 64
                self.items.append(
                    (head["probe"], int(head["seed"]) + i, c["probability"], level, sh["width_smoothness"],
                     sh["thickness"], c["yScale"], c["vertical_rotation"], sh["distance_factor"], real, half, lo, hi)
                )

    def score(self, p, order=0, wform=0, wshift=0, loff=0, detail=False):
        total = np.zeros(3, np.int64)
        by = {}
        for name, seed, prob, level, sm, th, ys, rot, df, real, half, lo, hi in self.items:
            ours = np.zeros_like(real)
            carve_canyons(ours, seed, prob, level, sm, th, ys, rot, df, np.array(p, float), order, wform, wshift, loff, half)
            d = np.array(differ(real, ours, lo, hi))
            total += d
            by[name] = by.get(name, 0) + d
        if detail:
            for name, d in by.items():
                print(f"    {name}: missing {d[0]} extra {d[1]} common {d[2]}")
        return (total[0] + total[1]) / max(1, total[0] + total[2])


def descend(data, p, free, scales, **opts):
    p = list(p)
    best = data.score(p, **opts)
    size = dict(scales)
    for _ in range(14):
        moved = False
        for k in free:
            i = NAMES.index(k)
            for sign in (1, -1):
                q = list(p)
                q[i] += sign * size[k]
                e = data.score(q, **opts)
                if e < best:
                    p, best, moved = q, e, True
                    break
        if not moved:
            size = {k: v / 2.5 for k, v in size.items()}
    return p, best


def fit_canyons(files):
    thin = Canyons(files, {"canyon_thin", "canyon_s1", "canyon_thin_rot"})
    small = Canyons(files, {"canyon_thin", "canyon_thin_rot"})
    small.items = small.items[:3] + small.items[-3:]
    print("canyon worlds", len(thin.items), len(small.items), flush=True)
    results = []
    for order in (0, 1):
        for wform in (0, 1, 2):
            for q in (1.0, 0.5, 1 / 6):
                p = list(START)
                if order == 1:
                    p[:5] = [0.0722, 0.7939, 0.7939, 0.1337, 0.6657]
                p[NAMES.index("q")] = q
                for yo in (0.0, 0.5):
                    p[NAMES.index("yo")] = yo
                    results.append((small.score(p, order=order, wform=wform), order, wform, q, yo, list(p)))
    results.sort(key=lambda r: r[0])
    for r in results[:12]:
        print("  start", round(r[0], 4), r[1:5], flush=True)
    scales = {"kp": 0.02, "dp": 0.1, "pp": 0.05, "ky": 0.02, "dy": 0.05, "yo": 0.25, "ja": 0.1, "jb": 0.1,
              "wa": 0.3, "thr": 0.05, "xo": 0.1, "q": 0.2, "hj": 0.1}
    for r in results[:3]:
        p, e = descend(small, r[5], list(scales), scales, order=r[1], wform=r[2])
        print("fit", round(e, 5), "order", r[1], "wform", r[2], {n: round(v, 4) for n, v in zip(NAMES, p)}, flush=True)
        for wshift, loff in itertools.product((-1, 0, 1), (-1, 0, 1)):
            print("   shift", wshift, "length", loff, round(small.score(p, order=r[1], wform=r[2], wshift=wshift, loff=loff), 5))
        thin.score(p, order=r[1], wform=r[2], detail=True)


def py_state(seed, cx, cz):
    return chunk_state(np.int64(seed), np.int64(cx), np.int64(cz))


def cave_counts(files):
    """Which nested bounded draw gives the number of caves, and which draws place each of them."""
    starts = []
    for path in files:
        head, rows = load(path)
        if head["probe"] != "cave_many":
            continue
        half = head["spec"]["radius"] * 16
        real = np.zeros((2 * half, HEIGHT, 2 * half), np.uint8)
        real[rows[:, 0] + half, rows[:, 1] + 64, rows[:, 2] + half] = 1
        for i, carver in enumerate(head["spec"]["carvers"]):
            level = carver["set"]["y"]["absolute"]
            for cx in range(-half // 16 + 1, half // 16 - 1):
                for cz in range(-half // 16 + 1, half // 16 - 1):
                    s = py_state(int(head["seed"]) + i, cx, cz)
                    s, u = flt(s)
                    if u <= carver["set"]["probability"]:
                        box = real[cx * 16 + half : cx * 16 + 16 + half, level + 60 : level + 69, cz * 16 + half : cz * 16 + 16 + half]
                        starts.append((s, box))
    empty = np.array([b.sum() == 0 for _, b in starts])
    print("cave starts", len(starts), "empty", int(empty.sum()), flush=True)
    out = []
    for depth in (1, 2, 3, 4):
        for bound in range(2, 41):
            for add in (0, 1):
                bad = placed = tried = 0
                for (s, box), none in zip(starts, empty):
                    n = bound
                    t = s
                    for d in range(depth):
                        t, n = nint(t, n)
                        if d < depth - 1:
                            n += add
                            if n <= 0:
                                break
                    n = max(n, 0)
                    bad += (n > 0 and none)
                    if n > 0:
                        t, a = nint(t, 16)
                        t, b = nint(t, 16)
                        tried += 1
                        placed += int(box[max(a - 1, 0) : a + 2, 3:6, max(b - 1, 0) : b + 2].any())
                out.append((placed / max(tried, 1) - bad / len(starts), depth, bound, add, bad, placed, tried))
    out.sort(reverse=True)
    for r in out[:15]:
        print("  count", tuple(round(float(v), 3) for v in r))


def main():
    files = sorted(f for d in sys.argv[1:] for f in glob.glob(os.path.join(d, "**", "*.carved.gz"), recursive=True))
    print(len(files), "probe files")
    cave_counts(files)
    fit_canyons(files)


if __name__ == "__main__":
    main()
