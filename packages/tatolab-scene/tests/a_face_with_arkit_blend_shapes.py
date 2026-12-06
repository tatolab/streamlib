# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A cartoon face as a .glb whose one mesh has a morph target for each of the blendshapes Face
Landmarker reports, named as it names them, such as `jawOpen` and `eyeBlinkLeft`: a head with
eyes, eyelids, brows and a mouth that open, blink, rise and smile as those targets are weighed.
The head sits on a neck, skinned to a skeleton of two joints, `Neck` and its child `Head`, so
posing `Head` turns the whole head on the neck.

Run as a script to write it: `python a_face_with_arkit_blend_shapes.py face.glb`.
"""

from __future__ import annotations

import json
import math
import struct
import sys
from pathlib import Path

import numpy

#: Face Landmarker's blendshapes but its `_neutral`, as it names them.
ARKIT_BLEND_SHAPES = (
    "browDownLeft", "browDownRight", "browInnerUp", "browOuterUpLeft", "browOuterUpRight",
    "cheekPuff", "cheekSquintLeft", "cheekSquintRight", "eyeBlinkLeft", "eyeBlinkRight",
    "eyeLookDownLeft", "eyeLookDownRight", "eyeLookInLeft", "eyeLookInRight", "eyeLookOutLeft",
    "eyeLookOutRight", "eyeLookUpLeft", "eyeLookUpRight", "eyeSquintLeft", "eyeSquintRight",
    "eyeWideLeft", "eyeWideRight", "jawForward", "jawLeft", "jawOpen", "jawRight", "mouthClose",
    "mouthDimpleLeft", "mouthDimpleRight", "mouthFrownLeft", "mouthFrownRight", "mouthFunnel",
    "mouthLeft", "mouthLowerDownLeft", "mouthLowerDownRight", "mouthPressLeft",
    "mouthPressRight", "mouthPucker", "mouthRight", "mouthRollLower", "mouthRollUpper",
    "mouthShrugLower", "mouthShrugUpper", "mouthSmileLeft", "mouthSmileRight",
    "mouthStretchLeft", "mouthStretchRight", "mouthUpperUpLeft", "mouthUpperUpRight",
    "noseSneerLeft", "noseSneerRight",
)

#: Where each joint stands: the neck's base, and the head's pivot above it.
NECK_BASE = -1.6
HEAD_PIVOT = -0.9

SKIN, WHITE, BLACK, BROW, LIPS = range(5)
COLOURS = {
    SKIN: (0.9, 0.68, 0.52),
    WHITE: (0.95, 0.95, 0.95),
    BLACK: (0.03, 0.03, 0.03),
    BROW: (0.25, 0.15, 0.08),
    LIPS: (0.55, 0.08, 0.1),
}

#: The face looks along +Z with Y up, so its left is +X.
EYES = {"Left": 0.35, "Right": -0.35}
#: How much taller than wide the head is.
HEAD_HEIGHT = 1.15
EYE_HEIGHT = 0.25


def on_the_head(x: float, y: float, lift: float) -> "tuple[float, float, float]":
    """A point of a feature at `(x, y)` on the face, `lift` in front of the head's surface."""
    return (x, y, math.sqrt(max(0.0, 1.0 - x * x - (y / HEAD_HEIGHT) ** 2)) + lift)


def a_disc(cx: float, cy: float, rx: float, ry: float, lift: float, sides: int = 24):
    """A filled ellipse facing +Z: its centre, then its rim."""
    points = [on_the_head(cx, cy, lift)]
    for side in range(sides):
        angle = 2 * math.pi * side / sides
        points.append(on_the_head(cx + rx * math.cos(angle), cy + ry * math.sin(angle), lift))
    triangles = [(0, 1 + side, 1 + (side + 1) % sides) for side in range(sides)]
    return points, triangles


def a_band(x0: float, x1: float, y0: float, y1: float, lift: float, columns: int = 8):
    """A strip from `x0` to `x1`, `y0` to `y1`, facing +Z, `columns` cells across."""
    points = []
    for column in range(columns + 1):
        x = x0 + (x1 - x0) * column / columns
        points.append(on_the_head(x, y0, lift))
        points.append(on_the_head(x, y1, lift))
    triangles = []
    for column in range(columns):
        a, b, c, d = 2 * column, 2 * column + 1, 2 * column + 2, 2 * column + 3
        triangles += [(a, c, b), (b, c, d)]
    return points, triangles


def a_head(rings: int = 24, segments: int = 32):
    points = []
    for ring in range(rings + 1):
        polar = math.pi * ring / rings
        for segment in range(segments + 1):
            azimuth = 2 * math.pi * segment / segments
            points.append(
                (math.sin(polar) * math.sin(azimuth), math.cos(polar) * HEAD_HEIGHT, math.sin(polar) * math.cos(azimuth))
            )
    triangles = []
    for ring in range(rings):
        for segment in range(segments):
            a = ring * (segments + 1) + segment
            b = a + segments + 1
            triangles += [(a, b, a + 1), (a + 1, b, b + 1)]
    return points, triangles


class Part:
    """One primitive of the face: its points, triangles and colour, how far in front of the
    head it sits, if it is a feature on it, and how far each morph target moves each point."""

    def __init__(self, points, triangles, colour: int, lift: "float | None" = None) -> None:
        self.points = numpy.array(points, dtype=numpy.float32)
        self.triangles = numpy.array(triangles, dtype=numpy.uint32)
        self.colour = colour
        self.lift = lift
        self.targets = {name: numpy.zeros_like(self.points) for name in ARKIT_BLEND_SHAPES}
        #: How much the `Head` joint moves each point, the `Neck` joint moving the rest.
        self.head_weights = numpy.ones(len(self.points), dtype=numpy.float32)

    def move(self, name: str, where, by: "tuple[float, float]") -> None:
        """Make target `name` move the points `where` selects by `by` across and up: a feature
        stays on the head as it moves."""
        dx, dy = by
        for index in numpy.arange(len(self.points))[where]:
            x, y, z = self.points[index]
            if self.lift is None:
                moved = (x + dx, y + dy, z)
            else:
                moved = on_the_head(x + dx, y + dy, self.lift)
            self.targets[name][index] += numpy.array(moved, dtype=numpy.float32) - self.points[index]


def a_neck(rings: int = 6, segments: int = 24):
    """A tube from the neck's base up into the head."""
    points = []
    for ring in range(rings + 1):
        y = NECK_BASE + (HEAD_PIVOT - NECK_BASE + 0.4) * ring / rings
        for segment in range(segments + 1):
            azimuth = 2 * math.pi * segment / segments
            points.append((0.35 * math.sin(azimuth), y, 0.35 * math.cos(azimuth)))
    triangles = []
    for ring in range(rings):
        for segment in range(segments):
            a = ring * (segments + 1) + segment
            b = a + segments + 1
            triangles += [(a, a + 1, b), (a + 1, b + 1, b)]
    return points, triangles


def the_parts() -> "list[Part]":
    neck = Part(*a_neck(), SKIN)
    # The neck bends from its base to the head's pivot.
    neck.head_weights = numpy.clip((neck.points[:, 1] - NECK_BASE) / (HEAD_PIVOT - NECK_BASE), 0.0, 1.0)
    head = Part(*a_head(), SKIN)
    chin = (head.points[:, 1] < -0.45) & (head.points[:, 2] > 0.2)
    head.move("jawOpen", chin, (0.0, -0.25))
    parts = [neck, head]
    for side, x in EYES.items():
        white = Part(*a_disc(x, EYE_HEIGHT, 0.17, 0.13, 0.01), WHITE, 0.01)
        pupil = Part(*a_disc(x, EYE_HEIGHT, 0.065, 0.065, 0.02), BLACK, 0.02)
        lid = Part(*a_band(x - 0.2, x + 0.2, EYE_HEIGHT + 0.15, EYE_HEIGHT + 0.45, 0.03), SKIN, 0.03)
        lid.move(f"eyeBlink{side}", slice(None), (0.0, -0.3))
        lid.move(f"eyeWide{side}", slice(None), (0.0, 0.05))
        brow = Part(*a_band(x - 0.2, x + 0.2, 0.55, 0.62, 0.04), BROW, 0.04)
        inner = numpy.abs(brow.points[:, 0]) < abs(x)
        brow.move("browInnerUp", inner, (0.0, 0.15))
        brow.move(f"browOuterUp{side}", ~inner, (0.0, 0.15))
        brow.move(f"browDown{side}", slice(None), (0.0, -0.08))
        parts += [white, pupil, lid, brow]
    mouth = Part(*a_disc(0.0, -0.45, 0.28, 0.05, 0.02, sides=32), LIPS, 0.02)
    lower = mouth.points[:, 1] < -0.45
    mouth.move("jawOpen", lower, (0.0, -0.22))
    for side, sign in (("Left", 1.0), ("Right", -1.0)):
        corner = mouth.points[:, 0] * sign > 0.15
        mouth.move(f"mouthSmile{side}", corner, (0.04 * sign, 0.12))
        mouth.move(f"mouthFrown{side}", corner, (0.0, -0.1))
    parts.append(mouth)
    return parts


def face_glb() -> bytes:
    """The face as a .glb."""
    binary = bytearray()
    views: "list[dict]" = []
    accessors: "list[dict]" = []

    def accessor(array: numpy.ndarray, kind: str, component: int, target: "int | None") -> int:
        while len(binary) % 4:
            binary.append(0)
        view = {"buffer": 0, "byteOffset": len(binary), "byteLength": array.nbytes}
        if target is not None:
            view["target"] = target
        views.append(view)
        binary.extend(array.tobytes())
        entry = {"bufferView": len(views) - 1, "componentType": component, "count": len(array), "type": kind}
        if kind == "VEC3":
            entry["min"] = array.min(axis=0).tolist()
            entry["max"] = array.max(axis=0).tolist()
        accessors.append(entry)
        return len(accessors) - 1

    primitives = []
    for part in the_parts():
        positions = accessor(part.points, "VEC3", 5126, 34962)
        indices = accessor(part.triangles.reshape(-1), "SCALAR", 5125, 34963)
        joints = numpy.tile(numpy.array([1, 0, 0, 0], dtype=numpy.uint8), (len(part.points), 1))
        weights = numpy.zeros((len(part.points), 4), dtype=numpy.float32)
        weights[:, 0] = part.head_weights
        weights[:, 1] = 1.0 - part.head_weights
        unmoved = None
        targets = []
        for name in ARKIT_BLEND_SHAPES:
            offsets = part.targets[name]
            if not offsets.any():
                if unmoved is None:
                    unmoved = accessor(offsets, "VEC3", 5126, None)
                targets.append({"POSITION": unmoved})
            else:
                targets.append({"POSITION": accessor(offsets, "VEC3", 5126, None)})
        primitives.append(
            {
                "attributes": {
                    "POSITION": positions,
                    "JOINTS_0": accessor(joints, "VEC4", 5121, 34962),
                    "WEIGHTS_0": accessor(weights, "VEC4", 5126, 34962),
                },
                "indices": indices,
                "material": part.colour,
                "targets": targets,
            }
        )
    # Each joint's inverse bind matrix, column by column: the move back from where it stands.
    inverse_binds = numpy.array(
        [numpy.eye(4, dtype=numpy.float32) for _ in range(2)], dtype=numpy.float32
    )
    inverse_binds[0][3][1] = -NECK_BASE
    inverse_binds[1][3][1] = -HEAD_PIVOT
    inverse_bind_accessor = accessor(inverse_binds.reshape(2, 16), "MAT4", 5126, None)
    document = {
        "asset": {"version": "2.0", "generator": "a_face_with_arkit_blend_shapes.py"},
        "scene": 0,
        "scenes": [{"nodes": [0, 1]}],
        "nodes": [
            {"name": "Face", "mesh": 0, "skin": 0},
            {"name": "Neck", "translation": [0.0, NECK_BASE, 0.0], "children": [2]},
            {"name": "Head", "translation": [0.0, HEAD_PIVOT - NECK_BASE, 0.0]},
        ],
        "skins": [{"name": "Skeleton", "joints": [1, 2], "inverseBindMatrices": inverse_bind_accessor}],
        "meshes": [{"name": "Face", "primitives": primitives, "extras": {"targetNames": list(ARKIT_BLEND_SHAPES)}}],
        "materials": [
            {"pbrMetallicRoughness": {"baseColorFactor": [*COLOURS[colour], 1.0], "metallicFactor": 0.0, "roughnessFactor": 0.6}}
            for colour in sorted(COLOURS)
        ],
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{"byteLength": len(binary)}],
    }
    text = json.dumps(document).encode()
    text += b" " * (-len(text) % 4)
    binary.extend(b"\0" * (-len(binary) % 4))
    total = 12 + 8 + len(text) + 8 + len(binary)
    return (
        struct.pack("<4sII", b"glTF", 2, total)
        + struct.pack("<I4s", len(text), b"JSON")
        + text
        + struct.pack("<I4s", len(binary), b"BIN\0")
        + bytes(binary)
    )


if __name__ == "__main__":
    Path(sys.argv[1]).write_bytes(face_glb())
