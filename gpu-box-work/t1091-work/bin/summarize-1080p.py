# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
import json, pathlib, statistics, sys
root = pathlib.Path(sys.argv[1])
for commit in ["3f94ff989", "f2f6bae87", "4d1585e21"]:
    rows = []
    for run in sorted(root.glob(f"{commit}-run*/virtual-set-1080p/stress-benchmark.json")):
        render = json.loads(run.read_text())["scene_renders"][0]
        split = {p["part"]: p["median_ms"] for p in render["submission_split"]}
        rows.append((render["frames"], render["whole_frame"]["median_ms"], render["whole_frame"]["p99_ms"],
                     render["cpu_wait"]["median_ms"], render["gpu_time"]["median_ms"],
                     split.get("pass building", 0) + split.get("wire and hand-off", 0),
                     render["frame_period"]["p99_ms"]))
    for r in rows:
        print(f"{commit} frames={r[0]} whole_med={r[1]:.2f} whole_p99={r[2]:.2f} cpu_wait={r[3]:.2f} gpu={r[4]:.2f} build+wire={r[5]:.2f} period_p99={r[6]:.2f}")
    if rows:
        print(f"{commit} MEDIAN whole_med={statistics.median(r[1] for r in rows):.2f} build+wire={statistics.median(r[5] for r in rows):.2f} frames={statistics.median(r[0] for r in rows)}")
