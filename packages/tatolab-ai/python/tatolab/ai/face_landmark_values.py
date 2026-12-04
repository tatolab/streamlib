# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What `FaceLandmarks` hands on, read out of one Face Landmarker result: the blendshapes as a
bundle, the head as a Transform and the face points as the rows the points tensor holds.
"""

from __future__ import annotations

import dataclasses
import re
from collections.abc import Iterable, Sequence
from dataclasses import dataclass
from typing import Protocol

import numpy
from tatolab.stream import Transform

__all__ = [
    "FACE_POINT_COUNT",
    "FACE_POINT_VALUES_PER_POINT",
    "Blendshapes",
    "blendshape_member_named",
    "blendshapes_of",
    "face_point_rows_of",
    "head_transform_of",
    "next_detection_ms",
    "rgb_channels_of_pixels",
]

#: The points Face Landmarker places on a face: its 468 mesh points and the 10 iris points.
FACE_POINT_COUNT = 478

#: Each point's x and y, as fractions of the frame's width and height from its top-left
#: corner, and its z, depth on the scale of x with the head's centre near 0.
FACE_POINT_VALUES_PER_POINT = 3


@dataclass(frozen=True)
class Blendshapes:
    """How far the face makes each of the 52 ARKit expressions, each from 0 to 1, by the
    blendshape's name in snake case: `mouth_smile_left` is Face Landmarker's
    `mouthSmileLeft`."""

    neutral: float = 0.0
    brow_down_left: float = 0.0
    brow_down_right: float = 0.0
    brow_inner_up: float = 0.0
    brow_outer_up_left: float = 0.0
    brow_outer_up_right: float = 0.0
    cheek_puff: float = 0.0
    cheek_squint_left: float = 0.0
    cheek_squint_right: float = 0.0
    eye_blink_left: float = 0.0
    eye_blink_right: float = 0.0
    eye_look_down_left: float = 0.0
    eye_look_down_right: float = 0.0
    eye_look_in_left: float = 0.0
    eye_look_in_right: float = 0.0
    eye_look_out_left: float = 0.0
    eye_look_out_right: float = 0.0
    eye_look_up_left: float = 0.0
    eye_look_up_right: float = 0.0
    eye_squint_left: float = 0.0
    eye_squint_right: float = 0.0
    eye_wide_left: float = 0.0
    eye_wide_right: float = 0.0
    jaw_forward: float = 0.0
    jaw_left: float = 0.0
    jaw_open: float = 0.0
    jaw_right: float = 0.0
    mouth_close: float = 0.0
    mouth_dimple_left: float = 0.0
    mouth_dimple_right: float = 0.0
    mouth_frown_left: float = 0.0
    mouth_frown_right: float = 0.0
    mouth_funnel: float = 0.0
    mouth_left: float = 0.0
    mouth_lower_down_left: float = 0.0
    mouth_lower_down_right: float = 0.0
    mouth_press_left: float = 0.0
    mouth_press_right: float = 0.0
    mouth_pucker: float = 0.0
    mouth_right: float = 0.0
    mouth_roll_lower: float = 0.0
    mouth_roll_upper: float = 0.0
    mouth_shrug_lower: float = 0.0
    mouth_shrug_upper: float = 0.0
    mouth_smile_left: float = 0.0
    mouth_smile_right: float = 0.0
    mouth_stretch_left: float = 0.0
    mouth_stretch_right: float = 0.0
    mouth_upper_up_left: float = 0.0
    mouth_upper_up_right: float = 0.0
    nose_sneer_left: float = 0.0
    nose_sneer_right: float = 0.0


_BLENDSHAPE_MEMBER_NAMES = frozenset(
    field.name for field in dataclasses.fields(Blendshapes)
)

_A_WORD_STARTING_IN_CAPITALS = re.compile(r"(?<!^)(?=[A-Z])")


class Category(Protocol):
    """One blendshape score as Face Landmarker states it."""

    category_name: str | None
    score: float


class Landmark(Protocol):
    """One face point as Face Landmarker states it."""

    x: float | None
    y: float | None
    z: float | None


def blendshape_member_named(category_name: str) -> str | None:
    """The `Blendshapes` member Face Landmarker's category `category_name` fills, such as
    `mouth_smile_left` for `mouthSmileLeft`; `None` for a name it does not know."""
    member_name = _A_WORD_STARTING_IN_CAPITALS.sub(
        "_", category_name.lstrip("_")
    ).lower()
    return member_name if member_name in _BLENDSHAPE_MEMBER_NAMES else None


def blendshapes_of(categories: Iterable[Category]) -> Blendshapes:
    """The bundle of one face's scores, each clamped to 0 to 1; a blendshape the result does
    not name, or names with no finite score, is 0."""
    scores: dict[str, float] = {}
    for category in categories:
        member_name = blendshape_member_named(category.category_name or "")
        if member_name is None or not numpy.isfinite(category.score):
            continue
        scores[member_name] = min(max(float(category.score), 0.0), 1.0)
    return Blendshapes(**scores)


def head_transform_of(matrix: numpy.ndarray) -> Transform | None:
    """The head's Transform from Face Landmarker's facial transformation matrix, the 4 by 4
    that moves its canonical face, in centimetres, to where the head is in front of the camera;
    `None` for a matrix of another shape or holding a value that is not finite."""
    numbers = numpy.asarray(matrix, dtype=numpy.float64)
    if numbers.shape != (4, 4) or not numpy.isfinite(numbers).all():
        return None
    return Transform.from_parts(numbers.reshape(16).tolist())


def face_point_rows_of(landmarks: Sequence[Landmark]) -> numpy.ndarray | None:
    """A `[FACE_POINT_COUNT, 3]` float32 array of one face's points, x, y and z each; `None`
    when the result holds another count of points or a point that is not finite."""
    if len(landmarks) != FACE_POINT_COUNT:
        return None
    rows = numpy.array(
        [
            (
                numpy.nan if point.x is None else point.x,
                numpy.nan if point.y is None else point.y,
                numpy.nan if point.z is None else point.z,
            )
            for point in landmarks
        ],
        dtype=numpy.float32,
    )
    if not numpy.isfinite(rows).all():
        return None
    return rows


def rgb_channels_of_pixels(pixels: numpy.ndarray, texture_format: str) -> numpy.ndarray:
    """The red, green and blue channels of a `[height, width, 4]` frame in `texture_format`, one
    of the 8-bit RGBA or BGRA formats, as a contiguous `[height, width, 3]` uint8 array."""
    if texture_format.startswith("bgra"):
        return numpy.ascontiguousarray(pixels[:, :, 2::-1])
    return numpy.ascontiguousarray(pixels[:, :, :3])


def next_detection_ms(frame_timestamp_ns: int, last_detection_ms: int | None) -> int:
    """The timestamp in milliseconds Face Landmarker's video mode is given for a frame stamped
    `frame_timestamp_ns`: the frame's own, or one past the last when the frame's does not move
    forward, since video mode refuses a timestamp that does not."""
    frame_ms = frame_timestamp_ns // 1_000_000
    if last_detection_ms is None:
        return frame_ms
    return max(frame_ms, last_detection_ms + 1)
