# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Face points to 3D node places a face's points in the scene where the scene's camera sees them on
the live face, at the head's own depth."""

from __future__ import annotations

import math
from typing import Any

import numpy
import pytest

from tatolab.scene import face_points_to_3d
from tatolab.scene.face_points_to_3d import (
    FACE_POINTS_MIDDLE,
    POSITIONS_ATTRIBUTE,
    FacePointsTo3D,
    face_points_in_the_scene,
    how_far_ahead_the_points_are,
)
from tatolab.scene.places_in_the_picture import PictureView
from tatolab.sdk import Transform
from test_instances_node import ArrivingValues, a_tensor
from test_scene_node import RecordingOutputPin, ValueInput

ASPECT, FIELD_OF_VIEW = 16 / 9, 63.0
VIEW = PictureView(ASPECT, FIELD_OF_VIEW)

#: A few of the canonical face's points, in its centimeters, whose middle is the face's own.
CANONICAL = numpy.array(FACE_POINTS_MIDDLE) + numpy.array(
    [[0, 0, 3.3], [3, 2, -0.7], [-3, 2, -0.7], [0, -4, -1.9]], dtype=numpy.float64
)


def a_head_at(place: "tuple[float, float, float]", turned_degrees: float) -> Transform:
    """A head at `place` in front of the camera, turned about its own Y."""
    cosine, sine = math.cos(math.radians(turned_degrees)), math.sin(math.radians(turned_degrees))
    x, y, z = place
    return Transform.from_parts([cosine, 0, sine, x, 0, 1, 0, y, -sine, 0, cosine, z, 0, 0, 0, 1])


def as_face_landmarks_sees(head: Transform) -> "tuple[numpy.ndarray, numpy.ndarray]":
    """The canonical points `head` carries, in centimeters in front of the camera, and as Face
    landmarks hands them on: shares of the picture, and depth on the scale of across."""
    matrix = numpy.array(head.numbers).reshape(4, 4)
    carried = CANONICAL @ matrix[:3, :3].T + matrix[:3, 3]
    half_height = math.tan(math.radians(FIELD_OF_VIEW) / 2)
    half_width = half_height * ASPECT
    ahead = -carried[:, 2]
    middle = -(matrix[2, :3] @ numpy.array(FACE_POINTS_MIDDLE) + matrix[2, 3])
    across = 0.5 + carried[:, 0] / (2 * half_width * ahead)
    down = 0.5 - carried[:, 1] / (2 * half_height * ahead)
    return carried, numpy.stack([across, down, (ahead - middle) / (2 * half_width * middle)], axis=1)


@pytest.mark.parametrize("turned", [-40, 0, 25])
def test_each_point_is_placed_where_the_head_carries_it(turned: float):
    head = a_head_at((6, -3, -55), turned)
    carried, points = as_face_landmarks_sees(head)

    assert face_points_in_the_scene(points, head, VIEW, 1.0) == pytest.approx(carried, abs=1e-4)
    in_meters = face_points_in_the_scene(points, head, VIEW, 0.01)
    assert in_meters == pytest.approx(carried / 100, abs=1e-6)


def test_the_points_follow_a_camera_that_moved_and_a_scene_in_meters():
    head = a_head_at((0, 0, -50), 0)
    carried, points = as_face_landmarks_sees(head)
    camera = Transform.from_parts([1, 0, 0, 2, 0, 1, 0, 1.5, 0, 0, 1, 4, 0, 0, 0, 1])

    placed = face_points_in_the_scene(points, head, PictureView(ASPECT, FIELD_OF_VIEW, camera), 0.01)

    assert placed == pytest.approx(carried / 100 + numpy.array([2, 1.5, 4]), abs=1e-6)


def test_a_face_with_no_head_transform_is_half_a_meter_ahead():
    assert how_far_ahead_the_points_are(None) == pytest.approx(50 - 4.159)
    assert how_far_ahead_the_points_are(a_head_at((0, 0, -50), 0)) == pytest.approx(50 - 4.159)


def test_each_face_that_arrives_hands_on_its_positions_and_unreadable_points_hand_on_nothing(
    monkeypatch: pytest.MonkeyPatch,
):
    warnings: "list[str]" = []
    monkeypatch.setattr(face_points_to_3d.log, "warning", warnings.append)
    _, points = as_face_landmarks_sees(a_head_at((0, 0, -50), 0))
    positions = RecordingOutputPin()
    each_face: Any = FacePointsTo3D.__wrapped__(
        face_points=ArrivingValues(a_tensor(points.tolist()), a_tensor([[1, 2]]), a_tensor([[1, 2]]), None),
        head_transform=ValueInput(None),
        picture_width=ValueInput(1280),
        picture_height=ValueInput(720),
        field_of_view=ValueInput(FIELD_OF_VIEW),
        camera=ValueInput(None),
        units_per_centimeter=ValueInput(1.0),
        positions=positions,
    )

    for _ in range(4):
        each_face(None)

    (written,) = positions.writes
    values = written[POSITIONS_ATTRIBUTE]
    assert values.shape == (len(points), 3) and values.dtype == numpy.float32 and values.flags["C_CONTIGUOUS"]
    assert warnings == ["Face points to 3D keeps its last positions: its `values` is [1, 2], not [n, 3]"]
