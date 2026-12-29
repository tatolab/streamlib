# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Detections to boxes node: turns what a detector found in a picture into one box in the scene
for each, as the values an Instances node draws its copies from.
"""

from __future__ import annotations

import colorsys
import math
from collections.abc import Sequence
from dataclasses import dataclass
from typing import Annotated, Any, Callable

import numpy

from tatolab.sdk import (
    Description,
    Input,
    InputPin,
    NumberRange,
    OutputPin,
    PinMeaning,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Tensor,
    Transform,
    node,
)

from .places_in_the_picture import PictureView

#: How far around the color wheel the next class's color is: the golden ratio's share, which
#: keeps the colors of classes numbered close together far apart.
_HUE_BETWEEN_CLASSES = (math.sqrt(5.0) - 1.0) / 2.0

_CLASS_COLOR_SATURATION = 0.8

#: The name each Tensor's one attribute has.
VALUES_ATTRIBUTE = "values"


@dataclass(frozen=True)
class Detection:
    """One thing a detector found: what it is, how sure the detector is, and its box in the
    picture's pixels, from its top-left corner to its bottom-right."""

    class_index: int = 0
    class_name: str = ""
    confidence: float = 0.0
    left: float = 0.0
    top: float = 0.0
    right: float = 0.0
    bottom: float = 0.0


@dataclass(frozen=True, eq=False)
class BoxesInTheScene:
    """One box for each detection, as rows of float32: at least one row, since a Tensor holds no
    empty array, so with nothing detected the one row is a box of no size."""

    positions: "numpy.ndarray"
    sizes: "numpy.ndarray"
    colors: "numpy.ndarray"
    labels: "list[str]"

    @property
    def count(self) -> int:
        """How many detections there are."""
        return len(self.labels)


def color_of_class(class_index: int) -> "tuple[float, float, float]":
    """The red, green and blue every box of class `class_index` has."""
    return colorsys.hsv_to_rgb(class_index * _HUE_BETWEEN_CLASSES % 1.0, _CLASS_COLOR_SATURATION, 1.0)


def is_a_box(detection: Detection) -> bool:
    """Whether `detection` has a box to draw: its sides finite and in order."""
    sides = (detection.left, detection.top, detection.right, detection.bottom)
    return (
        all(math.isfinite(side) for side in sides)
        and detection.right > detection.left
        and detection.bottom > detection.top
    )


def boxes_in_the_scene(
    detections: "Sequence[Detection]", view: PictureView, picture_height: float, distance: float, depth: float
) -> BoxesInTheScene:
    """A box for each of `detections`, found in a picture `picture_height` pixels high that `view`
    sees: its front covers the detection's box from `distance` in front of the camera, and it
    reaches `depth` further back. A detection with no box to draw has none."""
    boxed = [detection for detection in detections if is_a_box(detection)]
    if not boxed:
        nothing = numpy.zeros((1, 3), dtype=numpy.float32)
        return BoxesInTheScene(nothing, nothing, nothing, [])
    sides = numpy.array([(each.left, each.top, each.right, each.bottom) for each in boxed], dtype=numpy.float64)
    top_left, bottom_right = sides[:, :2], sides[:, 2:]
    picture = numpy.array([picture_height * view.aspect, picture_height])
    in_front = view.seen_at((top_left + bottom_right) / 2.0 / picture, distance)
    in_front[:, 2] -= depth / 2.0
    faces = (bottom_right - top_left) / picture * view.size_at(distance)
    sizes = numpy.concatenate([faces, numpy.full((len(boxed), 1), depth)], axis=1)
    return BoxesInTheScene(
        numpy.ascontiguousarray(view.in_the_scene(in_front), dtype=numpy.float32),
        numpy.ascontiguousarray(view.sizes_in_the_scene(sizes), dtype=numpy.float32),
        numpy.array([color_of_class(each.class_index) for each in boxed], dtype=numpy.float32),
        [f"{each.class_name or each.class_index} {each.confidence:.2f}" for each in boxed],
    )


@node.meta(
    category="Math",
    description=(
        "Turn what a detector finds in a picture into boxes in a 3D scene: one place, size, "
        "color and label for each detection, for an Instances node to draw.\n\n"
        "Link a detector's list of detections to `detections`, each with `class_index`, "
        "`class_name`, `confidence` and its box in pixels as `left`, `top`, `right` and "
        "`bottom`, and set `picture_width` and `picture_height` to the size of the picture they "
        "were found in, or wire them from a Texture info node. Link `positions`, `sizes`, "
        "`colors`, `labels` and `count` to the inputs of the same names on an Instances node whose shape is "
        "a cube one unit wide, centered on its origin.\n\n"
        "Each box stands `distance` in front of the camera and covers its detection as the camera "
        "sees it. Set `field_of_view` to the vertical field of view of the scene's camera, and "
        "wire where that camera stands into `camera` if it moved from the origin. The boxes stay "
        "square to the scene's axes, so they face a camera that looks along -Z.\n\n"
        "Stamp the list with the stamp of the video frame it was found in, and Scene Render draws "
        "the boxes while its camera card shows that frame."
    ),
    conversion={"detections": ["positions", "sizes", "colors"]},
)
@node(execution="reactive")
def DetectionsToBoxes(
    *,
    detections: InputPin[
        Annotated[
            list[Detection],
            StreamDelivery("newest"),
            Description("What the detector found in the newest picture, boxes in the picture's pixels"),
        ]
    ],
    picture_width: Input[
        Annotated[int, NumberRange(minimum=1), Description("How wide the picture is, in pixels")]
    ] = Input(1920),
    picture_height: Input[
        Annotated[int, NumberRange(minimum=1), Description("How high the picture is, in pixels")]
    ] = Input(1080),
    field_of_view: Input[
        Annotated[
            float,
            NumberRange(minimum=1.0, maximum=170.0),
            Description("The scene camera's vertical field of view, in degrees"),
        ]
    ] = Input(63.0),
    camera: Input[
        Annotated[
            Transform | None,
            Description("Where the scene's camera stands; with none, at the origin, looking along -Z"),
        ]
    ] = Input(None),
    distance: Input[
        Annotated[
            float,
            NumberRange(minimum=0.001),
            Description("How far in front of the camera the boxes stand, in the scene's units"),
        ]
    ] = Input(10.0),
    depth: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            Description("How deep each box is, in the scene's units"),
        ]
    ] = Input(0.1),
    positions: OutputPin[
        Annotated[
            Tensor,
            PinMeaning("places in the scene"),
            Description("The middle of each box in the scene: a row of x, y and z for each"),
        ]
    ],
    sizes: OutputPin[
        Annotated[
            Tensor,
            PinMeaning("sizes in the scene"),
            Description("How wide, high and deep each box is: a row of three for each"),
        ]
    ],
    colors: OutputPin[
        Annotated[
            Tensor,
            PinMeaning("colors"),
            Description("Each box's red, green and blue, one color for each class"),
        ]
    ],
    labels: OutputPin[
        Annotated[list[str], Description("Each box's class and how sure the detector is, such as car 0.97")]
    ],
    count: OutputPin[Annotated[int, Description("How many boxes there are")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hands on, for each list of detections that arrives, one box in the scene for each. With
    none, `count` is 0 and the Tensors hold one box of no size, as a Tensor cannot be empty. Every
    output has the stamp of the list, so what draws the boxes knows the frame they were found in."""

    def each_list(_: RuntimeContextLimitedAccess) -> None:
        message = detections.read_message()
        if message is None:
            return
        found_at_ns = message.timestamp_ns
        height = picture_height.get()
        view = PictureView(picture_width.get() / height, field_of_view.get(), camera.get())
        boxes = boxes_in_the_scene(message.payload, view, height, distance.get(), depth.get())
        for pin, values in ((positions, boxes.positions), (sizes, boxes.sizes), (colors, boxes.colors)):
            # A Tensor write takes a mapping of name to array, which the pin's typed overloads
            # do not state.
            tensor: Any = {VALUES_ATTRIBUTE: values}
            pin.write(tensor, timestamp_ns=found_at_ns)
        labels.write(boxes.labels, timestamp_ns=found_at_ns)
        count.write(boxes.count, timestamp_ns=found_at_ns)

    return each_list
