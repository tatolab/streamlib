# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The switch between the street's film and driving through it."""

from __future__ import annotations

from typing import Annotated, NamedTuple

from tatolab.sdk import Description, node


class FilmOrDrive(NamedTuple):
    """What the World and the nodes that see and hear the street need, for the film or the drive."""

    running: Annotated[bool, Description("On while someone drives, for the World's `running`")]
    camera: Annotated[str, Description("The camera to look through and hear the street from")]
    shutter_angle: Annotated[float, Description("How long Motion Blur's shutter is open, in degrees of the time to the next picture")]


@node.meta(
    category="Neon street",
    description="Turn driving on to take the wheel: the world runs and the camera behind the car shows the street. Off, the film plays as it was shot.",
)
@node
def TakeTheWheel(  # noqa: N802
    driving: bool = False,
    film_camera: str = "/Street/Shot",
    driving_camera: str = "/AddedCameras/main_chase",
    film_shutter_angle: float = 180.0,
    driving_shutter_angle: float = 60.0,
) -> FilmOrDrive:
    return FilmOrDrive(
        running=driving,
        camera=driving_camera if driving else film_camera,
        # Blurred as long as the film is, the street smears through a whole swerve at a low picture rate.
        shutter_angle=driving_shutter_angle if driving else film_shutter_angle,
    )
