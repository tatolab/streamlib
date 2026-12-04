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
    model_input_side,
)


def test_each_size_has_a_checkpoint_pinned_to_one_revision() -> None:
    assert set(DEPTH_MODEL_BY_SIZE) == set(typing.get_args(DepthModelSize))
    for model in DEPTH_MODEL_BY_SIZE.values():
        assert model.repository.startswith("depth-anything/")
        assert len(model.revision) == 40
        int(model.revision, 16)


def test_the_default_input_size_is_a_whole_count_of_patches() -> None:
    assert model_input_side(DEFAULT_MODEL_INPUT_SIZE) == DEFAULT_MODEL_INPUT_SIZE


@pytest.mark.parametrize(
    ("input_size", "side"), [(518, 518), (520, 518), (525, 532), (140, 140), (1, 14)]
)
def test_the_input_size_rounds_to_the_nearest_whole_count_of_patches(
    input_size: int, side: int
) -> None:
    assert model_input_side(input_size) == side
    assert side % DEPTH_ANYTHING_PATCH_SIZE == 0
