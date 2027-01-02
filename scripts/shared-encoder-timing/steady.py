# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How much each model's depth and cutout change between neighboring frames where the picture itself stands still."""
import glob, numpy as np, torch
from PIL import Image
S, T = np.load("clip/shared.npz"), np.load("clip/today.npz"); n = min(len(S["depth"]), len(T["depth"]))
g = np.stack([np.array(Image.open(f).convert("L").resize((256, 256), Image.BOX), float) for f in sorted(glob.glob("clip/f/*.png"))[:n]])
people = (S["mask"][:n] | T["mask"][:n])[:, ::2, ::2]
still = (np.abs(np.diff(g, axis=0)) < 3) & ~people[1:] & ~people[:-1]; print("frames", n, "still share", round(still.mean(), 2))
for name, Z in (("shared", S), ("today", T)):
    d = Z["depth"][:n].astype(float); lo, hi = np.percentile(d, (2, 98)); d = (d - lo) / (hi - lo); step = np.abs(np.diff(d, axis=0))
    jump = np.abs(d[2:] - 2 * d[1:-1] + d[:-2]) / 2
    per = np.array([s[m].mean() for s, m in zip(step, still)]) * 100
    fix = d - np.median(d.reshape(n, -1), 1)[:, None, None]
    print(name, "depth change a frame, % of range: median frame", per.mean().round(3), "worst", per.max().round(3), "| flicker", round(jump[still[1:] & still[:-1]].mean() * 100, 3), "| on people", round(step[people[1:] & people[:-1]].mean() * 100, 3))
    m = Z["mask"][:n]; a = m.reshape(n, -1).sum(1); f = (m[1:] ^ m[:-1]).reshape(n - 1, -1).sum(1) / np.maximum(a[1:], 1) * 100
    back = ((m[2:] == m[:-2]) & (m[1:-1] != m[:-2])).reshape(n - 2, -1).sum(1) / np.maximum(a[1:-1], 1) * 100
    print(name, "cutout pixels flipped a frame, % of its area: mean", f.mean().round(2), "worst", f.max().round(2), "at frame", int(f.argmax()) + 1, "| flipped and back", back.mean().round(3), "| area min/max", a.min(), a.max())
# picture: three frames, their depths and cutouts
import matplotlib; cm = matplotlib.colormaps["inferno"]; rows = []
fr = [0, n // 2, n - 1]
for i in fr:
    im = np.array(Image.open(sorted(glob.glob("clip/f/*.png"))[i]).convert("RGB")); c = [im]
    for Z in (S, T):
        d = Z["depth"][:n]; lo, hi = np.percentile(d, (1, 99)); c.append((cm(np.clip((d[i] - lo) / (hi - lo), 0, 1))[..., :3] * 255).astype("uint8").repeat(2, 0).repeat(2, 1))
    for Z in (S, T): c.append(np.where(Z["mask"][i][..., None], im, (im * .15 + np.array([0, 150, 60]) * .85)).astype("uint8"))
    rows.append(np.concatenate(c, 1))
Image.fromarray(np.concatenate(rows)).resize((1600, 960)).save("clip/steady.png")
