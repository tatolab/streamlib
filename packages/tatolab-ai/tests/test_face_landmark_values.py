# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What `FaceLandmarks` hands on, read out of a Face Landmarker result."""

from __future__ import annotations

import dataclasses

import numpy
import pytest
from tatolab.ai.face_landmark_values import (
    FACE_POINT_COUNT,
    Blendshapes,
    blendshape_member_named,
    blendshapes_of,
    face_point_rows_of,
    head_transform_of,
    next_detection_ms,
    rgb_channels_of_pixels,
)

# Face Landmarker's 52 blendshape category names, in the order it answers them.
FACE_LANDMARKER_BLENDSHAPE_NAMES = [
    "_neutral",
    "browDownLeft",
    "browDownRight",
    "browInnerUp",
    "browOuterUpLeft",
    "browOuterUpRight",
    "cheekPuff",
    "cheekSquintLeft",
    "cheekSquintRight",
    "eyeBlinkLeft",
    "eyeBlinkRight",
    "eyeLookDownLeft",
    "eyeLookDownRight",
    "eyeLookInLeft",
    "eyeLookInRight",
    "eyeLookOutLeft",
    "eyeLookOutRight",
    "eyeLookUpLeft",
    "eyeLookUpRight",
    "eyeSquintLeft",
    "eyeSquintRight",
    "eyeWideLeft",
    "eyeWideRight",
    "jawForward",
    "jawLeft",
    "jawOpen",
    "jawRight",
    "mouthClose",
    "mouthDimpleLeft",
    "mouthDimpleRight",
    "mouthFrownLeft",
    "mouthFrownRight",
    "mouthFunnel",
    "mouthLeft",
    "mouthLowerDownLeft",
    "mouthLowerDownRight",
    "mouthPressLeft",
    "mouthPressRight",
    "mouthPucker",
    "mouthRight",
    "mouthRollLower",
    "mouthRollUpper",
    "mouthShrugLower",
    "mouthShrugUpper",
    "mouthSmileLeft",
    "mouthSmileRight",
    "mouthStretchLeft",
    "mouthStretchRight",
    "mouthUpperUpLeft",
    "mouthUpperUpRight",
    "noseSneerLeft",
    "noseSneerRight",
]


@dataclasses.dataclass
class Category:
    category_name: str | None
    score: float


@dataclasses.dataclass
class Landmark:
    x: float | None
    y: float | None
    z: float | None


def category(name: str, score: float) -> Category:
    return Category(category_name=name, score=score)


def test_every_face_landmarker_blendshape_fills_its_own_member() -> None:
    members = [
        blendshape_member_named(name) for name in FACE_LANDMARKER_BLENDSHAPE_NAMES
    ]

    assert members == [field.name for field in dataclasses.fields(Blendshapes)]


def test_a_blendshape_name_it_does_not_know_fills_nothing() -> None:
    assert blendshape_member_named("tongueOut") is None
    assert blendshape_member_named("") is None


def test_the_bundle_carries_each_score_by_its_member() -> None:
    bundle = blendshapes_of(
        [
            category("mouthSmileLeft", 0.75),
            category("eyeBlinkRight", 0.25),
            category("_neutral", 0.1),
        ]
    )

    assert bundle.mouth_smile_left == pytest.approx(0.75)
    assert bundle.eye_blink_right == pytest.approx(0.25)
    assert bundle.neutral == pytest.approx(0.1)
    assert bundle.jaw_open == 0.0


def test_a_score_outside_0_to_1_is_clamped_and_one_not_finite_is_0() -> None:
    bundle = blendshapes_of(
        [
            category("jawOpen", 1.0000002),
            category("cheekPuff", -1e-7),
            category("mouthPucker", float("nan")),
            category("tongueOut", 0.9),
        ]
    )

    assert bundle.jaw_open == 1.0
    assert bundle.cheek_puff == 0.0
    assert bundle.mouth_pucker == 0.0


def test_the_head_transform_is_the_matrix_row_by_row() -> None:
    matrix = numpy.arange(16, dtype=numpy.float32).reshape(4, 4)

    transform = head_transform_of(matrix)

    assert transform is not None
    assert transform.numbers == tuple(float(number) for number in range(16))


def test_a_matrix_of_another_shape_or_not_finite_is_no_transform() -> None:
    not_finite = numpy.eye(4)
    not_finite[0, 3] = numpy.inf

    assert head_transform_of(numpy.eye(3)) is None
    assert head_transform_of(not_finite) is None


def test_the_face_points_are_one_row_of_x_y_z_per_point() -> None:
    landmarks = [
        Landmark(x=index / 1000, y=1 - index / 1000, z=-index / 10000)
        for index in range(FACE_POINT_COUNT)
    ]

    rows = face_point_rows_of(landmarks)

    assert rows is not None
    assert rows.shape == (FACE_POINT_COUNT, 3)
    assert rows.dtype == numpy.float32
    assert rows[10].tolist() == pytest.approx([0.01, 0.99, -0.001])


def test_another_count_of_points_or_a_point_without_a_value_is_no_rows() -> None:
    whole = [Landmark(x=0.5, y=0.5, z=0.0) for _ in range(FACE_POINT_COUNT)]
    missing_z = [*whole[:-1], Landmark(x=0.5, y=0.5, z=None)]

    assert face_point_rows_of(whole[:468]) is None
    assert face_point_rows_of(missing_z) is None


def test_a_bgra_frame_hands_on_its_channels_as_red_green_blue() -> None:
    bgra = numpy.array([[[10, 20, 30, 255], [40, 50, 60, 255]]], dtype=numpy.uint8)

    rgb = rgb_channels_of_pixels(bgra, "bgra8_unorm")

    assert rgb.tolist() == [[[30, 20, 10], [60, 50, 40]]]
    assert rgb.flags["C_CONTIGUOUS"]


def test_an_rgba_frame_hands_on_its_first_three_channels() -> None:
    rgba = numpy.array([[[10, 20, 30, 255]]], dtype=numpy.uint8)

    assert rgb_channels_of_pixels(rgba, "rgba8_unorm").tolist() == [[[10, 20, 30]]]


def test_the_detection_timestamp_is_the_frames_and_always_moves_forward() -> None:
    assert next_detection_ms(5_000_000, None) == 5
    assert next_detection_ms(9_000_000, 5) == 9
    assert next_detection_ms(5_400_000, 5) == 6
    assert next_detection_ms(1_000_000, 5) == 6
