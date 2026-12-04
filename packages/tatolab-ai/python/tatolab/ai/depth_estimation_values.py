# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What `EstimateDepth` runs: the Depth Anything model behind each Size, and the extent a
frame is resized to before the model reads it."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Literal

__all__ = [
    "DEPTH_ANYTHING_IMAGE_MEAN",
    "DEPTH_ANYTHING_IMAGE_STD",
    "DEPTH_ANYTHING_PATCH_SIZE",
    "DEPTH_MODEL_BY_SIZE",
    "DEFAULT_MODEL_INPUT_SIZE",
    "DepthModel",
    "DepthModelSize",
    "model_input_extent",
]

DepthModelSize = Literal["small", "base", "large"]

#: The side Depth Anything was trained at: a frame's shorter side is resized to it.
DEFAULT_MODEL_INPUT_SIZE = 518

#: Depth Anything's ViT reads the frame in square patches of this many pixels, so both sides of
#: what it reads are whole multiples of it.
DEPTH_ANYTHING_PATCH_SIZE = 14

#: The per-channel mean and standard deviation Depth Anything's image processor normalises a
#: 0-1 RGB pixel by: ImageNet's.
DEPTH_ANYTHING_IMAGE_MEAN = (0.485, 0.456, 0.406)
DEPTH_ANYTHING_IMAGE_STD = (0.229, 0.224, 0.225)


@dataclass(frozen=True)
class DepthModel:
    """One Depth Anything checkpoint on the Hugging Face Hub, at a pinned revision."""

    repository: str
    revision: str
    licence: str


DEPTH_MODEL_BY_SIZE: dict[DepthModelSize, DepthModel] = {
    "small": DepthModel(
        "depth-anything/Depth-Anything-V2-Small-hf",
        "5426e4f0f36572d16453bbda7a8389317b1bef99",
        "Apache-2.0",
    ),
    "base": DepthModel(
        "depth-anything/Depth-Anything-V2-Base-hf",
        "b1958afc87fb45a9e3746cb387596094de553ed8",
        "CC-BY-NC-4.0",
    ),
    "large": DepthModel(
        "depth-anything/Depth-Anything-V2-Large-hf",
        "7581137eff8d4e94f6e796d3baea0e9fa79b22d2",
        "CC-BY-NC-4.0",
    ),
}


def model_input_extent(
    model_input_size: int, frame_width: int, frame_height: int
) -> tuple[int, int]:
    """The `(width, height)` a `frame_width` x `frame_height` frame is resized to for the model:
    its shorter side `model_input_size`, its aspect kept, and each side rounded to the nearest
    whole multiple of the patch size, at least one patch."""
    if frame_width <= 0 or frame_height <= 0:
        raise ValueError(
            f"a frame of {frame_width} x {frame_height} has no pixels to estimate depth in"
        )
    scale = model_input_size / min(frame_width, frame_height)

    def whole_patches(side: int) -> int:
        patches = round(side * scale / DEPTH_ANYTHING_PATCH_SIZE)
        return max(1, patches) * DEPTH_ANYTHING_PATCH_SIZE

    return whole_patches(frame_width), whole_patches(frame_height)
