# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Render the S-Log3 reference clip's frames through the ACES reference transforms, for
`cargo xtask render-score` to grade a capture of the clip against.

The clip and its frames are kept out of the repository and published nowhere: the clip's license
lets it be used, not handed on. `scripts/render_slog3_clip_reference.json` names where the clip
is downloaded from and the SHA-256 it and each frame must have; this script makes both in the
reference cache:

    uv run --with colour-science==0.4.7 --with opencolorio==2.6.0 --with numpy==2.5.5 \\
        --with pillow==13.0.0 scripts/render_slog3_reference.py [--cache target/render-score-references]

with ffmpeg 8.0 on the PATH. The frames are made, never downloaded, so those versions are the
ones the manifest's SHA-256s hold for: another can round a pixel or pack a PNG differently.

Each frame the manifest's shots name is decoded with ffmpeg to the clip's 8-bit 4:2:0 video
levels, converted to RGB by the BT.709 equations, taken back to the S-Log3 code values the camera
recorded, and converted to ACES2065-1
exactly as the Academy's `CSC.Sony.SLog3_SGamut3Cine_to_ACES` CTL does it: Sony's S-Log3
curve, then S-Gamut3.Cine's primaries to AP0 through CAT02, computed here by colour-science, a
library independent of OpenColorIO. OpenColorIO's ACES studio config then takes ACES2065-1
through the ACES 2.0 SDR view to the Rec.1886 Rec.709 display, the output transform Scene Render's
references are checked against Blender with. With `--write-manifest` it writes the frames'
SHA-256s into the manifest instead of checking them, for a new reference.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
from pathlib import Path
from typing import Any

import colour
import numpy
import PyOpenColorIO as OCIO
from PIL import Image

REPOSITORY = Path(__file__).resolve().parents[1]
MANIFEST = REPOSITORY / "scripts" / "render_slog3_clip_reference.json"
DEFAULT_CACHE = REPOSITORY / "target" / "render-score-references"
#: The tools the frames' SHA-256s hold for, as `uv run` takes them.
PINNED_TOOLS = "--with colour-science==0.4.7 --with opencolorio==2.6.0 --with numpy==2.5.5 --with pillow==13.0.0"


def sha256_of(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def the_clip(manifest: dict[str, Any], cache: Path) -> Path:
    """The clip in `cache`, downloaded from its source where it is missing or does not hash to
    the manifest's SHA-256."""
    source = manifest["footage"]
    clip = cache / source["file"]
    if clip.is_file() and sha256_of(clip) == source["sha256"]:
        return clip
    cache.mkdir(parents=True, exist_ok=True)
    partial = clip.with_suffix(clip.suffix + ".partial")
    subprocess.run(
        ["curl", "--fail", "--silent", "--show-error", "--location", "--retry", "3",
         "--user-agent", "Mozilla/5.0", "--output", str(partial), source["download_url"]],
        check=True,
    )
    if sha256_of(partial) != source["sha256"]:
        raise SystemExit(f"{source['download_url']} does not hash to the manifest's SHA-256 {source['sha256']}")
    partial.rename(clip)
    return clip


def recorded_code_values(clip: Path, frame: int, width: int, height: int) -> numpy.ndarray:
    """Frame `frame` of `clip`, an 8-bit 4:2:0 BT.709 picture, at `width x height` as the S-Log3 code
    values the camera recorded, each a 10-bit code over 1023.

    ffmpeg only decodes and scales the frame as its Y, Cb and Cr planes; they are converted here by
    the BT.709 equations themselves, because swscale's YUV to RGB comes out a level or two dark.
    Chroma is upsampled linearly from where H.264 sites it, left of each pixel pair and between
    the rows. The video levels are then taken back to the legal range they were recorded in."""
    planes = numpy.frombuffer(
        subprocess.run(
            ["ffmpeg", "-v", "error", "-i", str(clip), "-vf", f"select=eq(n\\,{frame}),scale={width}:{height}:flags=bicubic,format=yuv420p",
             "-frames:v", "1", "-f", "rawvideo", "-"],
            check=True, capture_output=True,
        ).stdout,
        dtype=numpy.uint8,
    ).astype(numpy.float64)
    luma_size, chroma_size = width * height, (width // 2) * (height // 2)
    luma = planes[:luma_size].reshape(height, width)
    cb = upsampled_chroma(planes[luma_size:luma_size + chroma_size].reshape(height // 2, width // 2))
    cr = upsampled_chroma(planes[luma_size + chroma_size:luma_size + 2 * chroma_size].reshape(height // 2, width // 2))
    y, pb, pr = (luma - 16.0) / 219.0, (cb - 128.0) / 224.0, (cr - 128.0) / 224.0
    full_range = numpy.stack(
        [y + 1.5748 * pr, y - 0.187324 * pb - 0.468124 * pr, y + 1.8556 * pb], axis=-1
    )
    return (64.0 + 876.0 * full_range) / 1023.0


def upsampled_chroma(chroma: numpy.ndarray) -> numpy.ndarray:
    """A 4:2:0 chroma plane at full size, each sample sited as H.264 sites it by default: on the
    left pixel of its pair, and halfway between its two rows."""
    rows, columns = chroma.shape
    across = numpy.empty((rows, columns * 2))
    across[:, 0::2] = chroma
    across[:, 1:-1:2] = (chroma[:, :-1] + chroma[:, 1:]) / 2.0
    across[:, -1] = chroma[:, -1]
    down = numpy.empty((rows * 2, columns * 2))
    down[0], down[-1] = across[0], across[-1]
    down[1:-1:2] = 0.75 * across[:-1] + 0.25 * across[1:]
    down[2::2] = 0.25 * across[:-1] + 0.75 * across[1:]
    return down


def aces_of_slog3(code_values: numpy.ndarray) -> numpy.ndarray:
    """ACES2065-1 from S-Log3 / S-Gamut3.Cine code values, as the Academy's CTL converts them."""
    linear = colour.models.log_decoding_SLog3(code_values, in_normalized_code_value=True, out_reflection=True)
    to_ap0 = colour.matrix_RGB_to_RGB(
        colour.RGB_COLOURSPACES["S-Gamut3.Cine"], colour.RGB_COLOURSPACES["ACES2065-1"],
        chromatic_adaptation_transform="CAT02",
    )
    return linear @ to_ap0.T


def displayed(aces: numpy.ndarray, output: dict[str, str]) -> numpy.ndarray:
    """`aces` through the output transform `output` names, as 8-bit display code values."""
    config = OCIO.Config.CreateFromFile(output["config"])
    view = OCIO.DisplayViewTransform(src="ACES2065-1", display=output["display"], view=output["view"])
    pixels = numpy.ascontiguousarray(aces.astype(numpy.float32).reshape(-1, 3))
    config.getProcessor(view).getDefaultCPUProcessor().applyRGB(pixels)
    return numpy.clip(numpy.round(pixels.reshape(aces.shape) * 255.0), 0, 255).astype(numpy.uint8)


def main() -> None:
    arguments = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    arguments.add_argument("--cache", type=Path, default=DEFAULT_CACHE)
    arguments.add_argument("--write-manifest", action="store_true")
    parsed = arguments.parse_args()
    manifest = json.loads(MANIFEST.read_text())
    clip = the_clip(manifest, parsed.cache)
    reference = manifest["reference"]
    width, height = reference["width"], reference["height"]
    pictures = []
    for shot, plan in manifest["shots"].items():
        code_values = recorded_code_values(clip, plan["frame"], width, height)
        file = f"aces-{shot}-{width}x{height}.png"
        Image.fromarray(displayed(aces_of_slog3(code_values), reference["output"])).save(parsed.cache / file)
        pictures.append(
            {
                "file": file,
                "kind": "aces",
                "shot": shot,
                "width": width,
                "height": height,
                "sha256": sha256_of(parsed.cache / file),
                "url": f"unpublished: make it with `uv run {PINNED_TOOLS} scripts/render_slog3_reference.py`, "
                "ffmpeg 8.0 on the PATH",
            }
        )
    if parsed.write_manifest:
        manifest["reference"]["tools"] = {
            "colour_science": colour.__version__,
            "opencolorio": OCIO.__version__,
            "numpy": numpy.__version__,
            "pillow": Image.__version__,
            "ffmpeg": subprocess.run(["ffmpeg", "-version"], check=True, capture_output=True, text=True).stdout.split()[2],
        }
        manifest["pictures"] = pictures
        MANIFEST.write_text(json.dumps(manifest, indent=2) + "\n")
        print(f"wrote {len(pictures)} frames' SHA-256s into {MANIFEST}")
        return
    recorded = {picture["file"]: picture["sha256"] for picture in manifest["pictures"]}
    differing = [picture["file"] for picture in pictures if recorded.get(picture["file"]) != picture["sha256"]]
    if differing:
        raise SystemExit(f"{', '.join(differing)} came out unlike the manifest records them")
    print(f"{len(pictures)} frames in {parsed.cache}, each as the manifest records it")


if __name__ == "__main__":
    main()
