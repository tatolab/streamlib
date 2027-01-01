# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Detections to boxes node turns what a detector found in a picture into one box in the scene for
each, which covers it as the scene's camera sees it."""

from __future__ import annotations

import math
from typing import Any

import numpy
import pytest

from tatolab.scene.detections_to_boxes import (
    VALUES_ATTRIBUTE,
    Detection,
    DetectionsToBoxes,
    boxes_in_the_scene,
    color_of_class,
)
from tatolab.scene.instances import copies_numbers
from tatolab.scene.places_in_the_picture import PictureView
from tatolab.sdk import Message, Transform
from test_scene_node import RecordingOutputPin, ValueInput

WIDTH, HEIGHT = 1920, 1080
FIELD_OF_VIEW = 63.0

CAR = Detection(2, "car", 0.9749, left=300, top=500, right=700, bottom=800)
PERSON = Detection(0, "person", 0.5, left=1500.5, top=200, right=1600, bottom=700.25)


def seen_at(points: "numpy.ndarray") -> "numpy.ndarray":
    """The pixel a camera at the origin looking along -Z sees each of `points` at."""
    focal_length = HEIGHT / 2 / math.tan(math.radians(FIELD_OF_VIEW) / 2)
    across = WIDTH / 2 + focal_length * points[:, 0] / -points[:, 2]
    down = HEIGHT / 2 - focal_length * points[:, 1] / -points[:, 2]
    return numpy.stack([across, down], axis=1)


@pytest.mark.parametrize("distance", [0.5, 10.0, 400.0])
def test_the_front_of_each_box_covers_its_detection_as_the_camera_sees_it(distance: float):
    boxes = boxes_in_the_scene([CAR, PERSON], PictureView(WIDTH / HEIGHT, FIELD_OF_VIEW), HEIGHT, distance, 2.0)

    front = boxes.positions + boxes.sizes * numpy.array([0, 0, 0.5])
    top_left = seen_at(front + boxes.sizes * numpy.array([-0.5, 0.5, 0]))
    bottom_right = seen_at(front + boxes.sizes * numpy.array([0.5, -0.5, 0]))
    assert top_left == pytest.approx(numpy.array([[300, 500], [1500.5, 200]]), abs=0.01)
    assert bottom_right == pytest.approx(numpy.array([[700, 800], [1600, 700.25]]), abs=0.01)
    assert front[:, 2].tolist() == pytest.approx([-distance, -distance], rel=1e-4)
    assert boxes.sizes[:, 2].tolist() == [2, 2]


def test_the_boxes_stand_in_front_of_the_camera_wherever_it_stands():
    # A quarter turn left, so the camera looks along -X, standing at (5, 6, 7).
    turned = Transform.from_parts([0, 0, 1, 5, 0, 1, 0, 6, -1, 0, 0, 7, 0, 0, 0, 1])
    middle = Detection(0, "dot", 1.0, WIDTH / 2 - 1, HEIGHT / 2 - 1, WIDTH / 2 + 1, HEIGHT / 2 + 1)

    boxes = boxes_in_the_scene([middle], PictureView(WIDTH / HEIGHT, FIELD_OF_VIEW, turned), HEIGHT, 10, 0)

    assert boxes.positions[0].tolist() == pytest.approx([-5, 6, 7])


def test_a_camera_rolled_on_its_side_lays_the_boxes_on_theirs():
    rolled = Transform.from_parts([0, -1, 0, 0, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1])
    upright = boxes_in_the_scene([CAR], PictureView(WIDTH / HEIGHT, FIELD_OF_VIEW), HEIGHT, 10, 2)

    boxes = boxes_in_the_scene([CAR], PictureView(WIDTH / HEIGHT, FIELD_OF_VIEW, rolled), HEIGHT, 10, 2)

    assert boxes.sizes[0] == pytest.approx(upright.sizes[0][[1, 0, 2]])


def test_a_camera_that_stretches_stretches_the_boxes_with_their_places():
    stretched = Transform.from_parts([2, 0, 0, 0, 0, 3, 0, 0, 0, 0, 4, 0, 0, 0, 0, 1])
    plain = boxes_in_the_scene([CAR], PictureView(WIDTH / HEIGHT, FIELD_OF_VIEW), HEIGHT, 10, 2)

    boxes = boxes_in_the_scene([CAR], PictureView(WIDTH / HEIGHT, FIELD_OF_VIEW, stretched), HEIGHT, 10, 2)

    assert boxes.positions == pytest.approx(plain.positions * [2, 3, 4])
    assert boxes.sizes == pytest.approx(plain.sizes * [2, 3, 4])


def test_each_box_is_labeled_and_colored_by_its_class():
    boxes = boxes_in_the_scene(
        [CAR, PERSON, CAR, Detection(7, "", 1.0, 0, 0, 1, 1)], PictureView(1, FIELD_OF_VIEW), HEIGHT, 1, 1
    )

    assert boxes.labels == ["car 0.97", "person 0.50", "car 0.97", "7 1.00"]
    assert boxes.colors[0].tolist() == boxes.colors[2].tolist() == pytest.approx(color_of_class(2))
    assert len({color_of_class(index) for index in range(80)}) == 80


def test_a_detection_with_no_box_is_left_out():
    none = [
        Detection(0, "flat", 1.0, 10, 10, 10, 20),
        Detection(0, "turned over", 1.0, 20, 10, 10, 20),
        Detection(0, "nowhere", 1.0, math.nan, 10, 10, 20),
    ]

    assert boxes_in_the_scene([*none, CAR], PictureView(1, FIELD_OF_VIEW), HEIGHT, 1, 1).labels == ["car 0.97"]


class ArrivingDetections:
    """A `detections` pin: each read takes the next list to arrive, the `n`th stamped `n`, or
    nothing once none is left."""

    def __init__(self, *lists: "list[Detection]") -> None:
        self.messages = [
            Message(payload=each, timestamp_ns=stamp, starts_group=True, lost_since_last_read=0, inbound_link="found")
            for stamp, each in enumerate(lists, start=1)
        ]

    def read_message(self) -> "Message[list[Detection]] | None":
        return self.messages.pop(0) if self.messages else None


def test_the_number_of_boxes_follows_the_detections_and_an_instances_node_draws_as_many():
    pins = {name: RecordingOutputPin() for name in ("positions", "sizes", "colors", "labels", "count")}
    each_list: Any = DetectionsToBoxes.__wrapped__(
        detections=ArrivingDetections([CAR, PERSON], [], [PERSON]),
        picture_width=ValueInput(WIDTH),
        picture_height=ValueInput(HEIGHT),
        field_of_view=ValueInput(FIELD_OF_VIEW),
        camera=ValueInput(None),
        distance=ValueInput(10.0),
        depth=ValueInput(0.1),
        **pins,
    )

    for _ in range(4):
        each_list(None)

    assert pins["count"].writes == [2, 0, 1], "nothing is written while nothing arrives"
    assert all(pin.stamps == [1, 2, 3] for pin in pins.values()), "each has the stamp of its list"
    assert pins["labels"].writes == [["car 0.97", "person 0.50"], [], ["person 0.50"]]
    for index, count in enumerate((2, 0, 1)):
        arrays = [pins[name].writes[index][VALUES_ATTRIBUTE] for name in ("positions", "sizes", "colors")]
        for values in arrays:
            assert values.shape == (max(count, 1), 3) and values.dtype == numpy.float32
            assert values.flags["C_CONTIGUOUS"]
        assert copies_numbers(count, *arrays)[1:] == (count, None)
    assert not pins["sizes"].writes[1][VALUES_ATTRIBUTE].any(), "an Instances node with no `count` wired draws nothing"
