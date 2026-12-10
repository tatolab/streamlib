# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Bakes the example's looks into .cube files with OpenColorIO's baker.

Each look is a grade made of OCIO's grading transforms in video style, the transforms the
Colour Grade node runs, so OCIO computes every value of each table. Run it from this folder:
`python bake_looks.py`, with OpenColorIO installed.
"""

from __future__ import annotations

import hashlib
import json
import uuid
from pathlib import Path

import PyOpenColorIO as OCIO

#: The edge of each baked table: 33 is the size grading tools exchange.
CUBE_SIZE = 33


def _primary(
    saturation: float = 1.0, lift: float = 0.0, gamma: float = 1.0, gain=(1.0, 1.0, 1.0), lift_tint=(0.0, 0.0, 0.0)
) -> OCIO.Transform:
    values = OCIO.GradingPrimary(OCIO.GRADING_VIDEO)
    values.saturation = saturation
    values.lift = OCIO.GradingRGBM(*lift_tint, lift)
    values.gamma = OCIO.GradingRGBM(1.0, 1.0, 1.0, gamma)
    values.gain = OCIO.GradingRGBM(*gain, 1.0)
    return OCIO.GradingPrimaryTransform(values, OCIO.GRADING_VIDEO, False)


def _tone(shadows=(1.0, 1.0, 1.0, 1.0), highlights=(1.0, 1.0, 1.0, 1.0), s_contrast: float = 1.0) -> OCIO.Transform:
    values = OCIO.GradingTone(OCIO.GRADING_VIDEO)
    values.shadows = OCIO.GradingRGBMSW(*shadows, values.shadows.start, values.shadows.width)
    values.highlights = OCIO.GradingRGBMSW(*highlights, values.highlights.start, values.highlights.width)
    values.scontrast = s_contrast
    return OCIO.GradingToneTransform(values, OCIO.GRADING_VIDEO, False)


def _group(*transforms: OCIO.Transform) -> OCIO.GroupTransform:
    group = OCIO.GroupTransform()
    for transform in transforms:
        group.appendTransform(transform)
    return group


#: Each look by its file name.
LOOKS = {
    # Golden hour: a strong warm cast, warm highlights, soft lifted blacks and fuller colour.
    "evening_news": _group(
        _primary(saturation=1.3, lift=0.04, gain=(1.22, 1.0, 0.74)),
        _tone(highlights=(1.25, 1.05, 0.8, 1.0), s_contrast=1.2),
    ),
    # Cold steel: a strong blue cast, hard contrast and colours held back.
    "cool_broadcast": _group(
        _primary(saturation=0.8, gain=(0.8, 0.97, 1.25)),
        _tone(shadows=(0.8, 0.95, 1.3, 1.0), s_contrast=1.5),
    ),
    # Teal shadows against warm highlights, as a film grade sets skin against its background.
    "teal_and_orange": _group(
        _primary(saturation=1.3, gain=(1.1, 1.0, 0.86), lift_tint=(-0.05, 0.02, 0.08)),
        _tone(shadows=(0.4, 1.1, 1.7, 1.0), highlights=(1.55, 1.05, 0.5, 1.0), s_contrast=1.35),
    ),
    # Bleach bypass: most of the colour gone, crushed blacks and hard contrast.
    "bleach_bypass": _group(
        _primary(saturation=0.4, gamma=0.9),
        _tone(s_contrast=1.7),
    ),
}


def bake(name: str, transform: OCIO.Transform, folder: Path) -> Path:
    # The raw config's one space holds data, which OCIO leaves unprocessed, so the picture comes
    # from a display space of its own.
    config = OCIO.Config.CreateRaw()
    config.addColorSpace(OCIO.ColorSpace(name="picture", isData=False))
    graded = OCIO.ColorSpace(name=name, isData=False)
    graded.setTransform(transform, OCIO.COLORSPACE_DIR_FROM_REFERENCE)
    config.addColorSpace(graded)
    baker = OCIO.Baker()
    baker.setConfig(config)
    baker.setFormat("resolve_cube")
    baker.setInputSpace("picture")
    baker.setTargetSpace(name)
    baker.setCubeSize(CUBE_SIZE)
    path = folder / f"{name}.cube"
    path.write_text(baker.bake())
    write_the_sidecar(path)
    return path


def write_the_sidecar(path: Path) -> None:
    """The look's asset sidecar, with the table's new length and hash and the asset id it had."""
    sidecar = path.with_name(path.name + ".asset.json")
    content = path.read_bytes()
    asset = json.loads(sidecar.read_text())["asset"] if sidecar.exists() else str(uuid.uuid4())
    record = {
        "asset": asset,
        "content_byte_len": len(content),
        "content_sha256": hashlib.sha256(content).hexdigest(),
        "import_settings": {},
        "kind": "data",
    }
    sidecar.write_text(json.dumps(record, indent=2) + "\n")


if __name__ == "__main__":
    here = Path(__file__).resolve().parent
    for look_name, look in LOOKS.items():
        print(bake(look_name, look, here))
