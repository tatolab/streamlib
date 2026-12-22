# clip.py RUN_DIR LABEL SECONDS : RUN_DIR/clip.mp4, 960x540 at 60 fps, the captured frames held for
# as long as Scene Render took to draw them, over SECONDS from the first, with the label, the fps
# of each second and the node's CPU ms per frame burned in; and RUN_DIR/numbers.json.
import json, re, statistics, subprocess, sys, datetime
from pathlib import Path
run, label, seconds = Path(sys.argv[1]), sys.argv[2], float(sys.argv[3])
track = run / "track"
objects = [json.loads(l) for l in (track / "objects.jsonl").read_text().splitlines()]
with open(run / "encoded.h264", "wb") as stream:
    for o in objects:
        stream.write((track / o["file"]).read_bytes())
frames = run / "frames"; frames.mkdir(exist_ok=True)
subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "h264", "-i", str(run / "encoded.h264"),
                "-fps_mode", "passthrough", "-vf", "scale=960:540", "-q:v", "3", str(frames / "%05d.jpg")], check=True)
decoded = sorted(frames.glob("*.jpg"))
assert len(decoded) == len(objects), (len(decoded), len(objects))
t = [(o["timestamp_ns"] - objects[0]["timestamp_ns"]) / 1e9 for o in objects]
keep = [i for i, s in enumerate(t) if s < seconds]
periods = [(t[i + 1] - t[i]) * 1000 for i in keep[:-1]]
# The node's CPU per frame, from its own records over the read: whole frame less its wait on the GPU.
text = run.joinpath("run.txt").read_text()
read_from = float(re.search(r"read from ([\d.]+)", text).group(1))
records = []
for line in (run / "tatolabd.log").read_text(errors="replace").splitlines():
    if "Scene Render drew a frame" not in line:
        continue
    hms = line[:12]
    w = re.search(r"whole_frame_ms=([\d.]+)", line); g = re.search(r"gpu_wait_ms=([\d.]+)", line)
    e = re.search(r"program_epoch=(\d+)", line)
    if w and g:
        records.append((hms, float(w.group(1)) - float(g.group(1)), int(e.group(1)) if e else None))
day = datetime.datetime.fromtimestamp(read_from, datetime.timezone.utc).date()
def wall(hms):
    return datetime.datetime.combine(day, datetime.time.fromisoformat(hms), datetime.timezone.utc).timestamp()
window = [(wall(h) - read_from, c, e) for h, c, e in records if 0 <= wall(h) - read_from < seconds + 5]
cpu = [c for _, c, _ in window]
epochs = [e for _, _, e in window if e is not None]
per_second = []
for k in range(int(seconds)):
    n = sum(1 for i in keep if k <= t[i] < k + 1)
    cs = [c for s, c, _ in window if k <= s < k + 1]
    per_second.append((n, statistics.median(cs) if cs else None))
numbers = {
    "label": label, "frames": len(keep), "seconds": seconds,
    "average_fps": len(keep) / seconds,
    "p95_frame_ms": sorted(periods)[int(0.95 * len(periods))],
    "median_cpu_ms_per_frame": statistics.median(cpu),
    "program_epochs_in_window": (min(epochs), max(epochs), len(set(epochs)), len(epochs)) if epochs else None,
}
(run / "numbers.json").write_text(json.dumps(numbers, indent=1))
from PIL import Image, ImageDraw, ImageFont
font_big = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", 40)
font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", 30)
burned = run / "burned"; burned.mkdir(exist_ok=True)
listing = run / "frames.txt"
with open(listing, "w") as out:
    for i in keep:
        n, c = per_second[min(int(t[i]), len(per_second) - 1)]
        image = Image.open(decoded[i]).convert("RGB")
        draw = ImageDraw.Draw(image)
        for (x, y), words, f, color in (((16, 14), label, font_big, "white"),
                                        ((16, 486), f"{n} fps   CPU {c:.1f} ms/frame" if c is not None else f"{n} fps", font, "yellow")):
            box = draw.textbbox((x, y), words, font=f)
            draw.rectangle((box[0] - 8, box[1] - 6, box[2] + 8, box[3] + 6), fill=(0, 0, 0))
            draw.text((x, y), words, font=f, fill=color)
        path = burned / decoded[i].name
        image.save(path, quality=92)
        end = t[i + 1] if i + 1 < len(t) else t[i] + 1 / 60
        out.write(f"file '{path}'\nduration {min(end, seconds) - t[i]:.6f}\n")
    out.write(f"file '{burned / decoded[keep[-1]].name}'\n")
print(json.dumps(numbers))
