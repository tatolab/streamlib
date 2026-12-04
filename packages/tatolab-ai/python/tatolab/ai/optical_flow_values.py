# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What `OpticalFlow` hands on, read out of RAFT's answer: how far each pixel of the frame moved
since the frame before, in the frame's own pixels."""

from __future__ import annotations

from typing import Any

__all__ = [
    "OPTICAL_FLOW_MODEL_INPUT_HEIGHT",
    "OPTICAL_FLOW_MODEL_INPUT_WIDTH",
    "OPTICAL_FLOW_MODEL_PIXEL_MEAN",
    "OPTICAL_FLOW_MODEL_PIXEL_STD",
    "RAFT_FLOW_UPDATES",
    "motion_at_frame_size",
]

#: The size of the picture RAFT reads, 16:9 and a multiple of 8 on each side, as RAFT needs.
OPTICAL_FLOW_MODEL_INPUT_WIDTH = 512
OPTICAL_FLOW_MODEL_INPUT_HEIGHT = 288

#: The per-channel mean and standard deviation a 0-1 RGB pixel is normalised by, so RAFT reads
#: each channel from -1 to 1, as torchvision's RAFT transforms do.
OPTICAL_FLOW_MODEL_PIXEL_MEAN = (0.5, 0.5, 0.5)
OPTICAL_FLOW_MODEL_PIXEL_STD = (0.5, 0.5, 0.5)

#: How many times RAFT refines its answer: torchvision's default, and what its weights were
#: evaluated at.
RAFT_FLOW_UPDATES = 12


def motion_at_frame_size(flow: Any, frame_width: int, frame_height: int) -> Any:
    """`flow`, RAFT's `[1, 2, h, w]` answer in the model input's pixels, as a `[frame_height,
    frame_width, 2]` tensor of how far each frame pixel moved, right and down, in the frame's
    pixels.

    The model input stretches the frame to its own size, so each axis scales by its own ratio.
    """
    from torch.nn import functional

    _, _, flow_height, flow_width = flow.shape
    flow_at_frame_size = functional.interpolate(
        flow.float(),
        size=(frame_height, frame_width),
        mode="bilinear",
        align_corners=False,
    )[0]
    flow_at_frame_size[0] *= frame_width / flow_width
    flow_at_frame_size[1] *= frame_height / flow_height
    return flow_at_frame_size.permute(1, 2, 0)
