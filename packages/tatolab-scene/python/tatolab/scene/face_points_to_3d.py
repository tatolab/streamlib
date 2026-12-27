# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Face points to 3D node: turns the places of a face's points in the camera's picture into
places in the scene, on the face the scene is drawn over, for an Instances node to draw at.
"""

from __future__ import annotations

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
    log,
    node,
)

from .instances import values_of
from .places_in_the_picture import PictureView

#: The middle of the canonical face's 468 points, in its centimeters, which the depths of the
#: points Face landmarks hands on are measured from, as `scene_drawing::face_filter` has it.
FACE_POINTS_MIDDLE = (0.0, -0.676, 4.159)

#: How far in front of the camera a face's own origin is before a head transform says, in
#: centimeters, as Scene Render has it.
HEAD_UNSEEN_AHEAD = 50.0

#: The name the Tensor's one attribute has.
POSITIONS_ATTRIBUTE = "positions"


def how_far_ahead_the_points_are(head: "Transform | None") -> float:
    """How far in front of the camera the middle of the face's points is, in centimeters."""
    if head is None:
        return HEAD_UNSEEN_AHEAD - FACE_POINTS_MIDDLE[2]
    toward_the_camera = numpy.array(head.numbers[8:12], dtype=numpy.float64)
    return -float(toward_the_camera @ (*FACE_POINTS_MIDDLE, 1.0))


def face_points_in_the_scene(
    points: "numpy.ndarray", head: "Transform | None", view: PictureView, units_per_centimeter: float
) -> "numpy.ndarray":
    """Where each of `points` is in the scene, rows of x, y and z: where `view` sees it, at the
    depth of the head `head` places. `points` are rows of how far across and down the picture
    each is, as shares of its width and height from its top left, and how far behind the middle
    of the points it is, on the scale of across."""
    middle_ahead = how_far_ahead_the_points_are(head)
    picture_width_there, _ = view.size_at(middle_ahead)
    ahead = middle_ahead + points[:, 2].astype(numpy.float64) * picture_width_there
    in_front = view.seen_at(points[:, :2], ahead) * units_per_centimeter
    return numpy.ascontiguousarray(view.in_the_scene(in_front), dtype=numpy.float32)


@node.meta(
    category="Math",
    description=(
        "Turn a face's points in the camera's picture into places in a 3D scene, on the live "
        "face, for an Instances node to draw at.\n\n"
        "Link Face landmarks' `face_points` and `head_transform` to the inputs of the same "
        "names, and `positions` to an Instances node's `positions`. The scene is drawn over the "
        "same video, through a `CameraBackground`, so what stands at a point stays on it as the "
        "head turns.\n\n"
        "Set `picture_width` and `picture_height` to the video's size, or wire them from a "
        "Texture info node, `field_of_view` to the vertical field of view of the scene's camera, "
        "and `units_per_centimeter` to 1 for a scene in centimeters or 0.01 for one in meters. "
        "Wire where the scene's camera stands into `camera` if it moved from the origin."
    ),
    conversion={"face_points": "positions"},
)
@node(execution="reactive")
def FacePointsTo3D(
    *,
    face_points: InputPin[
        Annotated[
            Tensor,
            StreamDelivery("newest"),
            PinMeaning("places in the picture"),
            Description("The face's points in the picture, as Face landmarks hands them on"),
        ]
    ],
    head_transform: Input[
        Annotated[
            Transform | None,
            Description(
                "Where the head is in front of the camera, in centimeters, as Face landmarks "
                "hands it on; with none, half a meter ahead"
            ),
        ]
    ] = Input(None),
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
    units_per_centimeter: Input[
        Annotated[
            float,
            NumberRange(minimum=0.000001),
            Description("How many of the scene's units a centimeter is: 1 in centimeters, 0.01 in meters"),
        ]
    ] = Input(1.0),
    positions: OutputPin[
        Annotated[
            Tensor,
            PinMeaning("places in the scene"),
            Description("Where each point is in the scene: a row of x, y and z for each"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hands on, for the points of each face that arrive, where they are in the scene. Points it
    cannot read are said once and hand on nothing."""
    warned: "set[str]" = set()

    def each_face(_: RuntimeContextLimitedAccess) -> None:
        arrived = face_points.read()
        if arrived is None:
            return
        try:
            points = values_of(arrived, (3,))
        except ValueError as why:
            if str(why) not in warned:
                warned.add(str(why))
                log.warning(f"Face points to 3D keeps its last positions: {why}")
            return
        view = PictureView(picture_width.get() / picture_height.get(), field_of_view.get(), camera.get())
        placed = face_points_in_the_scene(points, head_transform.get(), view, units_per_centimeter.get())
        # A Tensor write takes a mapping of name to array, which the pin's typed overloads do not
        # state.
        tensor: Any = {POSITIONS_ATTRIBUTE: placed}
        positions.write(tensor)

    return each_face
