import sys

import cv2
import numpy as np

src, out, n = sys.argv[1], sys.argv[2], 5
a = cv2.imread(src, cv2.IMREAD_UNCHANGED).astype(np.float32) / 255
h, w = a.shape[:2]
y = np.linspace(0, 1, h)[:, None, None]
top, low = np.array([0xCB, 0xBE, 0xC6]) / 255.0, np.array([0xB9, 0xAB, 0xB6]) / 255.0
bg = np.broadcast_to(top[None, None] * (1 - y) + low[None, None] * y, (h, w, 3)).astype(np.float32)[..., ::-1].copy()
al = a[..., 3:]
bg = a[..., :3] * al + bg * (1 - al)
DIG = {"1": ["010", "110", "010", "010", "111"], "2": ["111", "001", "111", "100", "111"], "3": ["111", "001", "111", "001", "111"], "4": ["101", "101", "111", "001", "001"], "5": ["111", "100", "111", "001", "111"]}
k = max(2, int(h * 0.0135))
step = w * 21.0 / (21.0 * n + 2)
for i in range(n):
    cx = w / 2 + (i - (n - 1) / 2) * step
    x0, y0 = int(cx - 1.5 * k), int(h * 0.90)
    for r, row in enumerate(DIG[str(i + 1)]):
        for c, ch in enumerate(row):
            if ch == "1":
                bg[y0 + r * k : y0 + (r + 1) * k, x0 + c * k : x0 + (c + 1) * k] = np.array([0x5E, 0x46, 0x55])[::-1] / 255.0
cv2.imwrite(out, np.clip(bg * 255, 0, 255).astype(np.uint8), [cv2.IMWRITE_PNG_COMPRESSION, 9])
print(out, w, h)
