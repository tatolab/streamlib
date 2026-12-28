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

    def seen_at(self, places: "numpy.ndarray", ahead: "float | numpy.ndarray") -> "numpy.ndarray":
        """The points `ahead` of the camera that it sees at `places`, rows of how far across and
        how far down the picture each is, as shares of its width and height from its top left:
        rows of x, y and z in the camera's own space."""
        width, height = self.size_at(1.0)
        ahead = numpy.broadcast_to(ahead, places.shape[:1])
        across, down = places[:, 0], places[:, 1]
        return numpy.stack([(across - 0.5) * width * ahead, (0.5 - down) * height * ahead, -ahead], axis=1)

    def in_the_scene(self, in_front: "numpy.ndarray") -> "numpy.ndarray":
        """The scene's places of `in_front`, rows of x, y and z in the camera's own space."""
        if self.camera is None:
            return in_front
        matrix = numpy.array(self.camera.numbers, dtype=numpy.float64).reshape(4, 4)
        return in_front @ matrix[:3, :3].T + matrix[:3, 3]

    def sizes_in_the_scene(self, sizes: "numpy.ndarray") -> "numpy.ndarray":
        """How far along the scene's x, y and z a box of `sizes`, rows of how far along the camera's
        own, reaches once the camera's transform turns and stretches it."""
        if self.camera is None:
            return sizes
        matrix = numpy.array(self.camera.numbers, dtype=numpy.float64).reshape(4, 4)
        return sizes @ numpy.abs(matrix[:3, :3]).T
