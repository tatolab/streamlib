# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What `EstimateDepth` runs for each Size, and the extent a frame is resized to."""

from __future__ import annotations

import typing

import pytest
from tatolab.ai.depth_estimation_values import (
    DEFAULT_MODEL_INPUT_SIZE,
    DEPTH_ANYTHING_PATCH_SIZE,
    DEPTH_MODEL_BY_SIZE,
    DepthModelSize,
    model_input_extent,
)


def test_each_size_has_a_checkpoint_pinned_to_one_revision() -> None:
    assert set(DEPTH_MODEL_BY_SIZE) == set(typing.get_args(DepthModelSize))
    for model in DEPTH_MODEL_BY_SIZE.values():
        assert model.repository.startswith("depth-anything/")
        assert len(model.revision) == 40
        int(model.revision, 16)


def test_a_wide_frame_keeps_its_aspect_with_the_shorter_side_at_the_input_size() -> (
    None
):
    assert model_input_extent(DEFAULT_MODEL_INPUT_SIZE, 1280, 720) == (924, 518)


def test_a_tall_frame_has_its_width_at_the_input_size() -> None:
    assert model_input_extent(DEFAULT_MODEL_INPUT_SIZE, 720, 1280) == (518, 924)


@pytest.mark.parametrize(
    ("input_size", "width", "height"),
    [(518, 640, 480), (300, 1920, 1080), (1000, 333, 777), (14, 4000, 10)],
)
def test_each_side_is_a_whole_count_of_patches(
    input_size: int, width: int, height: int
) -> None:
    model_width, model_height = model_input_extent(input_size, width, height)

    assert model_width % DEPTH_ANYTHING_PATCH_SIZE == 0
    assert model_height % DEPTH_ANYTHING_PATCH_SIZE == 0
    assert min(model_width, model_height) >= DEPTH_ANYTHING_PATCH_SIZE


def test_a_frame_with_no_pixels_is_refused() -> None:
    with pytest.raises(ValueError, match="no pixels"):
        model_input_extent(DEFAULT_MODEL_INPUT_SIZE, 0, 720)
