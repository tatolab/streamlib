# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
"""Throwaway: run from the repository root as `python3 .../t17_measure.py <scratch dir> [name filter]`."""
import os, re, subprocess, sys

scratch = os.path.abspath(sys.argv[1]); only = sys.argv[2] if len(sys.argv) > 2 else "."
os.makedirs(scratch, exist_ok=True)
clip, neon, still = (f"{scratch}/{n}" for n in ("neon.mp4", "neon.rgba", "still.rgba"))
if not os.path.exists(neon):
    subprocess.run(["curl", "-fsSL", "-o", clip, "https://gh-artifact.tatolab.com/streamlib/tat-1026/proof/slide-after.mp4"], check=True)
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", clip, "-vf", "scale=1920:1080", "-pix_fmt", "rgba", "-f", "rawvideo", neon], check=True)
if not os.path.exists(still):
    picture = subprocess.run("git ls-files | grep complex_pattern.png | head -1", shell=True, capture_output=True, text=True, check=True).stdout.strip()
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", picture, "-vf", "scale=1920:1080", "-pix_fmt", "rgba", "-f", "rawvideo", still], check=True)
OLD = "mode=vbr max=200 vbv=1000 strong=0 gop=0"
M = 1_000_000
v = {}
def add(name, keys, bps=12 * M, src="neon", codec="h265"):
    v[f"{src}-{codec}-{name}"] = f"in={neon if src == 'neon' else still} codec={codec} " + (f"bps={bps} " if bps else "") + keys
for src, codec in (("neon", "h265"), ("still", "h265"), ("neon", "h264")):
    add("ref", "qp=1", None, src, codec)
    add("cqp18", "", None, src, codec)
    add("old", OLD, 12 * M, src, codec)
    add("cbr500", "mode=cbr max=100 vbv=500", 12 * M, src, codec)
add("old+strong", OLD.replace("strong=0", "strong=1")); add("old+gop", OLD.replace("gop=0", "gop=1"))
for ms in (1000, 250, 100, 17): add(f"cbr{ms}", f"mode=cbr max=100 vbv={ms}")
for ms in (1000, 500): add(f"vbr100-{ms}", f"mode=vbr max=100 vbv={ms}")
add("vbr150-500", "mode=vbr max=150 vbv=500")
for e in range(7): add(f"cbr500-effort{e}", f"mode=cbr max=100 vbv=500 effort={e}")
for t in ("ull", "hq", "default"): add(f"cbr500-{t}", f"mode=cbr max=100 vbv=500 tuning={t}")
for ms in (100, 17): add(f"cbr{ms}-ull", f"mode=cbr max=100 vbv={ms} tuning=ull")
add("rec-vbr200-1000-hq", "mode=vbr max=200 vbv=1000 tuning=hq")
for b in (6, 24):
    add(f"old-{b}M", OLD, b * M); add(f"cbr500-{b}M", "mode=cbr max=100 vbv=500", b * M)
chosen = {n: k for n, k in v.items() if re.search(only, n) or n.endswith("-ref")}
with open(f"{scratch}/variants", "w") as f: f.writelines(f"{n} {k}\n" for n, k in chosen.items())
subprocess.run(["cargo", "test", "-q", "-p", "streamlib-owned-device-video-codec-nodes", "--features", "hardware-tests", "--test", "t17_measure", "--", "--nocapture"],
               env={**os.environ, "MEASURE_VARIANTS": f"{scratch}/variants", "MEASURE_OUT": scratch}, check=True)
print("name | Mb/s | key KB | mean P KB | max P KB | worst queue ms | Y PSNR mean | Y min | U | V | encoder us mean | max")
for name, keys in chosen.items():
    path = f"{scratch}/{name}"
    if not os.path.exists(path + ".csv"): print(name, "| refused"); continue
    rows = [tuple(map(int, l.split(","))) for l in open(path + ".csv")]
    bps = int(re.search(r"bps=(\d+)", keys).group(1)) if "bps=" in keys else 12 * M
    queue = worst = 0.0
    for size, _, _ in rows:
        queue += size * 8 / bps * 1000; worst = max(worst, queue); queue = max(0.0, queue - 1000 / 60)
    ps = [s for s, k, _ in rows if not k]; ks = [s for s, k, _ in rows if k]; us = [u for *_, u in rows]
    line = f"{name} | {sum(s for s, *_ in rows) * 8 * 60 / len(rows) / 1e6:.2f} | {sum(ks) / len(ks) / 1000:.0f} | {sum(ps) / len(ps) / 1000:.1f} | {max(ps) / 1000:.0f} | {worst:.0f}"
    if not name.endswith("-ref"):
        src, codec = name.split("-")[:2]
        fmt = "hevc" if codec == "h265" else "h264"
        stats = path + ".psnr"
        subprocess.run(["ffmpeg", "-v", "error", "-r", "60", "-f", fmt, "-i", path + ".bin", "-r", "60", "-f", fmt, "-i", f"{scratch}/{src}-{codec}-ref.bin", "-lavfi", f"psnr=stats_file={stats}", "-f", "null", "-"], check=True)
        def col(key): return [min(float(x), 100.0) for x in re.findall(key + r":(\S+)", open(stats).read())]
        y, cu, cv = col("psnr_y"), col("psnr_u"), col("psnr_v")
        line += f" | {sum(y) / len(y):.2f} | {min(y):.2f} | {sum(cu) / len(cu):.2f} | {sum(cv) / len(cv):.2f}"
    else: line += " | - | - | - | -"
    print(line + f" | {sum(us) / len(us):.0f} | {max(us)}")
