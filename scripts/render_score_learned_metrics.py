# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

# /// script
# requires-python = ">=3.10"
# dependencies = [
#     "cvvdp==0.5.7",
#     "lpips==0.1.4",
#     "numpy>=1.26",
#     "pillow>=10",
#     "torch>=2.2",
# ]
# ///

"""The learned measures `cargo xtask render-score` reports beside FLIP and SSIM.

    uv run --script scripts/render_score_learned_metrics.py JOB_JSON RESULT_JSON

JOB_JSON names the pictures:

    {"stills": [{"name": "...", "reference": "a.png", "capture": "b.png", "mask": "m.png" | null}],
     "clip": {"reference": ["f0.png", ...], "capture": ["f0.png", ...],
              "frames_per_second": 60} | null}

RESULT_JSON gets LPIPS for each still, averaged over the pixels the mask leaves black, and
ColorVideoVDP's JOD for the clip:

    {"stills": {"<name>": <lpips>}, "clip": {"color_video_vdp_jod": <jod>} | null}

LPIPS (Zhang et al. 2018, BSD-2-Clause, https://github.com/richzhang/PerceptualSimilarity) runs
its AlexNet variant, lower is closer. ColorVideoVDP (Mantiuk et al. 2024, MIT,
https://github.com/gfxdisp/ColorVideoVDP) runs its standard 4K display model, on a 0–10 JOD
scale where 10 is indistinguishable. Both run on the GPU when torch finds one.
"""

import json
import sys
from pathlib import Path

import lpips
import numpy
import pycvvdp
import torch
from PIL import Image


def rgb_of(path: str) -> numpy.ndarray:
    return numpy.asarray(Image.open(path).convert("RGB"))


def lpips_tensor_of(rgb: numpy.ndarray, device: torch.device) -> torch.Tensor:
    """An HWC 8-bit picture as LPIPS's NCHW input on [-1, 1]."""
    unit = torch.from_numpy(rgb.copy()).permute(2, 0, 1).unsqueeze(0).float() / 255.0
    return (unit * 2.0 - 1.0).to(device)


def masked_lpips(model, still: dict, device: torch.device) -> float:
    with torch.no_grad():
        distance_map = model(
            lpips_tensor_of(rgb_of(still["reference"]), device),
            lpips_tensor_of(rgb_of(still["capture"]), device),
        )[0, 0]
    if still["mask"] is None:
        return float(distance_map.mean())
    counted = torch.from_numpy(rgb_of(still["mask"])[:, :, 0] < 128).to(device)
    return float(distance_map[counted].mean())


def clip_jod(clip: dict) -> float:
    reference = numpy.stack([rgb_of(path) for path in clip["reference"]])
    capture = numpy.stack([rgb_of(path) for path in clip["capture"]])
    metric = pycvvdp.cvvdp(display_name="standard_4k")
    jod, _ = metric.predict(
        capture, reference, dim_order="FHWC", frames_per_second=clip["frames_per_second"]
    )
    return float(jod)


def main() -> None:
    job_path, result_path = sys.argv[1], sys.argv[2]
    job = json.loads(Path(job_path).read_text())
    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    model = lpips.LPIPS(net="alex", spatial=True, verbose=False).to(device)
    result = {
        "stills": {still["name"]: masked_lpips(model, still, device) for still in job["stills"]},
        "clip": None if job["clip"] is None else {"color_video_vdp_jod": clip_jod(job["clip"])},
    }
    Path(result_path).write_text(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
