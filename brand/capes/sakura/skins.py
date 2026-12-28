import os
import sys

import cv2
import numpy as np

OUT = sys.argv[1]
os.makedirs(OUT, exist_ok=True)
SETS = {
    "tree": dict(hair="#8a6a72", top="#4a3d4e", trim="#e9bfca", leg="#6d5c6e", shoe="#efe3df", skin="#f2d3c4"),
    "sword": dict(hair="#3a2c38", top="#efe2df", trim="#cf8ea3", leg="#5b4759", shoe="#2f2531", skin="#f0cfc0"),
    "gate": dict(hair="#d9b9a8", top="#6b5a78", trim="#e9bfca", leg="#3c3148", shoe="#efe3df", skin="#f4d8ca"),
    "kitty": dict(hair="#2a2130", top="#e3b9c6", trim="#f7e9e6", leg="#4a3d55", shoe="#efe3df", skin="#f2d3c4"),
    "night": dict(hair="#e7c3cc", top="#2f2740", trim="#d99ab0", leg="#4a4060", shoe="#d9cfd9", skin="#f6dccf"),
}


def c(h):
    return np.array([int(h[i : i + 2], 16) for i in (1, 3, 5)], float)


def fill(h, w, col, rng, amt=0.035):
    return np.clip(c(col)[None, None] * (1 + rng.uniform(-amt, amt, (h, w, 1))), 0, 255)


def shade(a, k):
    return np.clip(a * k, 0, 255)


for n, (name, s) in enumerate(SETS.items()):
    r = np.random.default_rng(n)
    hair = fill(8, 8, s["hair"], r, 0.05)
    hair[1] = shade(hair[1], 1.10)
    hair[2, 1:7] = shade(hair[2, 1:7], 1.16)
    hair[5:, ::2] = shade(hair[5:, ::2], 0.92)
    hair[7] = shade(hair[7], 0.86)
    side = hair.copy()
    skin = fill(8, 8, s["skin"], r, 0.02)
    side[3:8, 5:8] = skin[3:8, 5:8]
    side[3, 5:8] = shade(side[3, 5:8], 0.92)
    side[4, 7] = c("#4a3440")
    top = fill(8, 8, s["hair"], r, 0.05)
    top[3:5, 2:6] = shade(top[3:5, 2:6], 1.10)
    arm = fill(12, 3, s["top"], r)
    arm[8] = c(s["trim"])
    arm[9] = shade(c(s["trim"]), 0.88)
    arm[10:] = fill(2, 3, s["skin"], r, 0.02)
    arm4 = np.concatenate([arm, arm[:, :1]], 1)
    body = fill(12, 8, s["top"], r)
    body[0:3, 1:7] = shade(body[0:3, 1:7], 0.88)
    body[11] = c(s["trim"])
    leg = fill(12, 4, s["leg"], r)
    leg[9:] = fill(3, 4, s["shoe"], r)
    leg[11] = shade(leg[11], 0.80)
    for part, a in dict(headback=hair, headside=side, headtop=top, arm=arm, armside=arm4, body=body, bodyside=body[:, :4], leg=leg, armtop=fill(4, 3, s["top"], r)).items():
        cv2.imwrite(f"{OUT}/{name}_{part}.png", a.astype(np.uint8)[..., ::-1])
print("skins", len(SETS))
