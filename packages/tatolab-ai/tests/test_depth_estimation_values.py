# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What `EstimateDepth` runs for each Size, and the extent a frame is resized to."""

from __future__ import annotations

import typing
from dataclasses import dataclass

import numpy
import pytest
from tatolab.ai.depth_estimation_values import (
    DEFAULT_MODEL_INPUT_SIZE,
    DEPTH_ANYTHING_PATCH_SIZE,
    DEPTH_MODEL_BY_SIZE,
    DepthModelSize,
    model_input_side,
    nearness_of,
    within_the_frame,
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


@dataclass(frozen=True)
class Landing:
    resized_width: int
    resized_height: int
    pad_left: int
    pad_top: int


def test_the_frame_part_of_the_answer_leaves_out_the_letterbox() -> None:
    answer = numpy.zeros((14, 14), dtype=numpy.float32)
    answer[4:10, :] = 1.0

    framed = within_the_frame(answer, Landing(14, 6, 0, 4))

    assert framed.shape == (6, 14)
    assert (framed == 1.0).all()


def test_the_nearest_pixel_is_1_and_the_farthest_0() -> None:
    inverse_depth = numpy.array([[2.0, 4.0], [6.0, 10.0]], dtype=numpy.float32)

    nearness = nearness_of(inverse_depth)

    assert nearness[1, 1] == pytest.approx(1.0)
    assert nearness[0, 0] == pytest.approx(0.0)
    assert nearness[0, 1] == pytest.approx(0.25)


def test_a_flat_answer_is_all_far() -> None:
    nearness = nearness_of(numpy.full((3, 3), 5.0, dtype=numpy.float32))

    assert (nearness == 0.0).all()


def test_a_small_spread_still_reaches_1_at_the_nearest() -> None:
    inverse_depth = numpy.array([[1.0, 1.0 + 4e-6]], dtype=numpy.float64)

    nearness = nearness_of(inverse_depth)

    assert nearness[0, 1] == pytest.approx(1.0)
    assert nearness[0, 0] == pytest.approx(0.0)
