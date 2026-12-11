# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""RAFT finds the part of a picture that moved and nothing elsewhere, and the motion reads in
the frame's own pixels."""

from __future__ import annotations

import numpy
import pytest
from pinned_test_picture import PORTRAIT, fetched_or_skipped, offline_skip
from tatolab.ai.optical_flow_values import (
    OPTICAL_FLOW_MODEL_INPUT_HEIGHT,
    OPTICAL_FLOW_MODEL_INPUT_WIDTH,
    OPTICAL_FLOW_MODEL_PIXEL_MEAN,
    OPTICAL_FLOW_MODEL_PIXEL_STD,
    RAFT_FLOW_UPDATES,
    motion_at_frame_size,
)


def test_the_motion_scales_each_axis_by_the_frame_over_the_model_input() -> None:
    import torch

    flow = torch.empty((1, 2, 4, 8))
    flow[0, 0] = 2.0
    flow[0, 1] = -3.0
    moved = motion_at_frame_size(flow, frame_width=32, frame_height=8)
    assert moved.shape == (8, 32, 2)
    assert torch.allclose(moved[..., 0], torch.full((8, 32), 8.0))
    assert torch.allclose(moved[..., 1], torch.full((8, 32), -6.0))


#: Where the moved patch sits in the first picture, its side, and how far right it moves, in
#: the model input's pixels.
PATCH_LEFT, PATCH_TOP, PATCH_SIDE = 160, 96, 96
PATCH_MOVE_RIGHT = 8

#: How far the patch's measured motion may land from its true move, and the most any still
#: pixel may seem to move, in the model input's pixels.
MOST_MOVE_ERROR = 1.0
MOST_STILL_MOTION = 0.5

#: The band around the patch, on either picture, left out of the still pixels: the background
#: the patch uncovers or covers has no true motion to find.
STILL_MARGIN = 24


def two_pictures_with_a_moved_patch() -> tuple[numpy.ndarray, numpy.ndarray]:
    """The portrait at the model input's size, twice, with a patch of its face pasted over the
    wall in the first and `PATCH_MOVE_RIGHT` pixels further right in the second."""
    from PIL import Image

    with Image.open(fetched_or_skipped(PORTRAIT)) as portrait:
        background = numpy.asarray(
            portrait.convert("RGB").resize(
                (OPTICAL_FLOW_MODEL_INPUT_WIDTH, OPTICAL_FLOW_MODEL_INPUT_HEIGHT),
                Image.Resampling.BILINEAR,
            ),
            dtype=numpy.uint8,
        )
    face = background[40 : 40 + PATCH_SIDE, 216 : 216 + PATCH_SIDE].copy()
    pictures = []
    for left in (PATCH_LEFT, PATCH_LEFT + PATCH_MOVE_RIGHT):
        picture = background.copy()
        picture[PATCH_TOP : PATCH_TOP + PATCH_SIDE, left : left + PATCH_SIDE] = face
        pictures.append(picture)
    return pictures[0], pictures[1]


def test_raft_finds_the_moved_patch_and_no_motion_on_the_still_background() -> None:
    import torch
    from torchvision.models.optical_flow import Raft_Small_Weights, raft_small

    offline_skip("RAFT Small's weights")
    model = raft_small(weights=Raft_Small_Weights.C_T_V2, progress=False).eval()
    first, second = two_pictures_with_a_moved_patch()
    mean = torch.tensor(OPTICAL_FLOW_MODEL_PIXEL_MEAN)[:, None, None]
    std = torch.tensor(OPTICAL_FLOW_MODEL_PIXEL_STD)[:, None, None]

    def model_input(picture: numpy.ndarray) -> torch.Tensor:
        """`picture` normalized as the node's model input kernel does it."""
        pixels = torch.from_numpy(picture).permute(2, 0, 1).float() / 255.0
        return ((pixels - mean) / std)[None]

    with torch.inference_mode():
        flow = model(
            model_input(first), model_input(second), num_flow_updates=RAFT_FLOW_UPDATES
        )[-1][0].numpy()

    rows = slice(PATCH_TOP + 8, PATCH_TOP + PATCH_SIDE - 8)
    columns = slice(PATCH_LEFT + 8, PATCH_LEFT + PATCH_SIDE - 8)
    assert numpy.median(flow[0, rows, columns]) == pytest.approx(
        PATCH_MOVE_RIGHT, abs=MOST_MOVE_ERROR
    )
    assert numpy.median(flow[1, rows, columns]) == pytest.approx(0, abs=MOST_MOVE_ERROR)

    still = numpy.ones(flow.shape[1:], dtype=bool)
    still[
        PATCH_TOP - STILL_MARGIN : PATCH_TOP + PATCH_SIDE + STILL_MARGIN,
        PATCH_LEFT - STILL_MARGIN : PATCH_LEFT
        + PATCH_MOVE_RIGHT
        + PATCH_SIDE
        + STILL_MARGIN,
    ] = False
    still_motion = numpy.hypot(flow[0][still], flow[1][still])
    assert numpy.percentile(still_motion, 99) < MOST_STILL_MOTION
