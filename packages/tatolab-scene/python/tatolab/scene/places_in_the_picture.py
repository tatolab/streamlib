# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Where a place in a camera's picture is in the scene: in front of a camera that sees as the one
that took the picture does, at a distance from it."""

from __future__ import annotations

import math
from typing import NamedTuple

import numpy

from tatolab.sdk import Transform


class PictureView(NamedTuple):
    """How a camera sees the picture it took: the camera looks along its own -Z, its Y up."""

    #: How wide the picture is for its height.
    aspect: float
    #: How much the camera sees from the picture's bottom to its top, in degrees.
    vertical_field_of_view_degrees: float
    #: Where the camera stands in the scene; `None` at the origin.
    camera: "Transform | None" = None

    def size_at(self, distance: float) -> "tuple[float, float]":
        """How wide and how high the whole picture is at `distance` in front of the camera."""
        height = 2.0 * distance * math.tan(math.radians(self.vertical_field_of_view_degrees) / 2.0)
        return height * self.aspect, height

    def in_the_scene(self, in_front: "numpy.ndarray") -> "numpy.ndarray":
        """The scene's places of `in_front`, rows of x, y and z in the camera's own space."""
        if self.camera is None:
            return in_front
        matrix = numpy.array(self.camera.numbers, dtype=numpy.float64).reshape(4, 4)
        return in_front @ matrix[:3, :3].T + matrix[:3, 3]
