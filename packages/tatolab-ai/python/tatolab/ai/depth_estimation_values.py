# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What `EstimateDepth` runs: the Depth Anything model behind each Size, and the side of the
square a frame is resized to before the model reads it."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Literal, Protocol

__all__ = [
    "DEPTH_ANYTHING_IMAGE_MEAN",
    "DEPTH_ANYTHING_IMAGE_STD",
    "DEPTH_ANYTHING_PATCH_SIZE",
    "DEPTH_MODEL_BY_SIZE",
    "DEFAULT_MODEL_INPUT_SIZE",
    "DepthModel",
    "DepthModelSize",
    "model_input_side",
    "nearness_of",
    "within_the_frame",
]

DepthModelSize = Literal["small", "base", "large"]

#: The side of the square Depth Anything was trained at.
DEFAULT_MODEL_INPUT_SIZE = 518

#: Depth Anything's ViT reads the frame in square patches of this many pixels, so both sides of
#: what it reads are whole multiples of it.
DEPTH_ANYTHING_PATCH_SIZE = 14

#: The per-channel mean and standard deviation a 0-1 RGB pixel is normalized by, as Depth Anything
#: was trained: ImageNet's.
DEPTH_ANYTHING_IMAGE_MEAN = (0.485, 0.456, 0.406)
DEPTH_ANYTHING_IMAGE_STD = (0.229, 0.224, 0.225)


@dataclass(frozen=True)
class DepthModel:
    """One Depth Anything checkpoint on the Hugging Face Hub, at a pinned revision."""

    repository: str
    revision: str
    license: str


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


def model_input_side(model_input_size: int) -> int:
    """The side of the square the model reads for an Input size of `model_input_size`: the
    nearest whole multiple of the patch size, at least one patch."""
    return (
        max(1, round(model_input_size / DEPTH_ANYTHING_PATCH_SIZE))
        * DEPTH_ANYTHING_PATCH_SIZE
    )


#: The least spread of a frame's inverse depth it is divided by, so a flat answer, such as a blank
#: frame's, is all far rather than a division by zero.
_SPREAD_FLOOR = 1e-6


class _FrameLanding(Protocol):
    """Where a frame landed in the model's input: its resized extent and its top-left pad."""

    @property
    def resized_width(self) -> int: ...
    @property
    def resized_height(self) -> int: ...
    @property
    def pad_left(self) -> int: ...
    @property
    def pad_top(self) -> int: ...


def within_the_frame[Array](inverse_depth: Array, landing: _FrameLanding) -> Array:
    """The `[height, width]` part of the model's answer that covers the frame, leaving out the
    letterbox's padding; `inverse_depth` is as wide and tall as the model's input."""
    return inverse_depth[  # type: ignore[index]
        landing.pad_top : landing.pad_top + landing.resized_height,
        landing.pad_left : landing.pad_left + landing.resized_width,
    ]


def nearness_of[Array](inverse_depth: Array) -> Array:
    """How near each pixel is, from 0 at the farthest to 1 at the nearest, from one frame's
    relative inverse depth, where larger is nearer."""
    farthest = inverse_depth.min()  # type: ignore[attr-defined]
    nearest = inverse_depth.max()  # type: ignore[attr-defined]
    spread = nearest - farthest  # type: ignore[operator]
    return (inverse_depth - farthest) / max(spread, _SPREAD_FLOOR)  # type: ignore[operator]
