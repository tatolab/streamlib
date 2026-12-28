# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The lit ball a Material node shows its material on: a small Scene Render of a ball under two
panels of light, drawn with the material as any object of a scene is.

It is drawn when the material changes and now and then beside, as a shader of its own or an image
becomes ready, rather than at every frame.
"""

from __future__ import annotations

import inspect
import math
import shutil
import tempfile
import time
import weakref
from pathlib import Path
from typing import Any

from tatolab.sdk import Input, RuntimeContextFullAccess, RuntimeContextLimitedAccess

from .scene_render import SceneRender
from .scene_state import AddedObject, MaterialState, SceneState

#: The picture's sides, in pixels.
LIT_BALL_SIZE = 128
#: How soon after a drawing another material, or another frame of one's picture, is drawn.
SECONDS_BETWEEN_CHANGES_DRAWN = 0.1
#: How soon after a drawing the same material is drawn again.
SECONDS_BETWEEN_DRAWINGS = 0.5
#: The time each drawing takes is reported under this name.
LIT_BALL_TIMING = "lit ball"

BALL = "/Preview/Ball"
_AROUND, _UP = 64, 32

#: What the ball leaves out of a Scene Render: what costs a pass and shows little on one object.
_LEFT_OUT = ("ambient_occlusion", "reflections", "bounced_light", "shadows")


def a_lit_ball_usda() -> str:
    """The stage of the ball: a sphere of radius 1 at the origin with texture coordinates twice
    around it, a camera down -Z at it, two panels of light and a dim dome."""
    points: "list[tuple[float, float, float]]" = []
    coordinates: "list[tuple[float, float]]" = []
    for row in range(_UP + 1):
        down = math.pi * row / _UP
        for column in range(_AROUND + 1):
            around = 2.0 * math.pi * column / _AROUND
            points.append((math.sin(down) * math.sin(around), math.cos(down), math.sin(down) * math.cos(around)))
            coordinates.append((2.0 * column / _AROUND, 1.0 - row / _UP))
    corners = [
        corner
        for row in range(_UP)
        for column in range(_AROUND)
        for at in (row * (_AROUND + 1) + column,)
        for corner in (at, at + _AROUND + 1, at + _AROUND + 2, at + 1)
    ]

    def listed(tuples: "list[Any]") -> str:
        return ", ".join("(" + ", ".join(f"{number:.6g}" for number in each) + ")" for each in tuples)

    return f"""#usda 1.0
(
    upAxis = "Y"
)

def Xform "Preview"
{{
    def Mesh "Ball"
    {{
        uniform token subdivisionScheme = "none"
        int[] faceVertexCounts = [{", ".join(["4"] * (_AROUND * _UP))}]
        int[] faceVertexIndices = [{", ".join(map(str, corners))}]
        point3f[] points = [{listed(points)}]
        normal3f[] normals = [{listed(points)}] (
            interpolation = "vertex"
        )
        texCoord2f[] primvars:st = [{listed(coordinates)}] (
            interpolation = "vertex"
        )
    }}

    def Camera "Camera"
    {{
        float focalLength = 50
        float horizontalAperture = 24
        float verticalAperture = 24
        float2 clippingRange = (0.1, 100)
        double3 xformOp:translate = (0, 0, 4.6)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }}

    def RectLight "Key"
    {{
        float inputs:width = 2
        float inputs:height = 2
        float inputs:intensity = 9
        double3 xformOp:translate = (-2.5, 2.5, 3)
        float3 xformOp:rotateXYZ = (-32.6, -39.8, 0)
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateXYZ"]
    }}

    def RectLight "Rim"
    {{
        float inputs:width = 1
        float inputs:height = 3
        float inputs:intensity = 6
        double3 xformOp:translate = (3, 0.5, 0)
        float3 xformOp:rotateXYZ = (0, 90, 0)
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:rotateXYZ"]
    }}

    def DomeLight "Dome"
    {{
        float inputs:intensity = 0.25
    }}
}}
"""


class _Held:
    """An input of the ball's Scene Render holding one value."""

    def __init__(self, value: Any) -> None:
        self._value = value

    def get(self) -> Any:
        return self._value


class _NothingLinked:
    """A pin of the ball's Scene Render with nothing linked to it."""

    def read(self) -> None:
        return None

    def get(self) -> "tuple[()]":
        return ()

    def write(self, *_: Any, **__: Any) -> None:
        pass


class _ArrivingBall:
    """The ball's Scene Render's `scene`: the newest state set, until another is."""

    def __init__(self) -> None:
        self.state: "SceneState | None" = None

    def read(self) -> "SceneState | None":
        return self.state


class _OfTheMaterial:
    """The Material's context as the ball's Scene Render is handed it: its reports, which are of
    a Scene Render's scene and passes, stay off the Material."""

    def __init__(self, ctx: RuntimeContextLimitedAccess) -> None:
        self._ctx = ctx

    def __getattr__(self, name: str) -> Any:
        return getattr(self._ctx, name)

    def report_contents(self, *_: Any, **__: Any) -> None:
        pass

    report_ready = report_not_ready = report_timing = report_contents


class LitBall:
    """A Scene Render of the ball, writing into `picture`, a Texture output of the node."""

    def __init__(self, ctx: RuntimeContextFullAccess, picture: Any) -> None:
        folder = tempfile.mkdtemp(prefix="tatolab-material-")
        self._remove_the_folder = weakref.finalize(self, shutil.rmtree, folder, True)
        self._stage = Path(folder) / "ball.usda"
        self._stage.write_text(a_lit_ball_usda())
        self._scene = _ArrivingBall()
        pins: "dict[str, Any]" = {}
        for name, parameter in inspect.signature(SceneRender.__wrapped__).parameters.items():
            default = parameter.default
            pins[name] = _Held(default.default) if isinstance(default, Input) else _NothingLinked()
        pins.update({name: _Held(False) for name in _LEFT_OUT})
        pins.update(
            width=_Held(LIT_BALL_SIZE), height=_Held(LIT_BALL_SIZE), scene=self._scene, render=picture, ctx=ctx
        )
        self._draw = SceneRender.__wrapped__(**pins)
        self._drawn_at = -math.inf
        self._drawn: Any = None

    def show(self, ctx: RuntimeContextLimitedAccess, material: MaterialState) -> None:
        """Draw the ball with `material` where it is due to be drawn again."""
        now = time.monotonic()
        wanted = (material, [(each.input, each.frame.surface_id, each.frame.timestamp_ns) for each in material.pictures])
        since = now - self._drawn_at
        if since < (SECONDS_BETWEEN_DRAWINGS if wanted == self._drawn else SECONDS_BETWEEN_CHANGES_DRAWN):
            return
        self._drawn_at, self._drawn = now, wanted
        ball = AddedObject("Ball", "", None, part=BALL, material=material.name)
        self._scene.state = SceneState(str(self._stage), added=(ball,), materials=(material,))
        self._draw(_OfTheMaterial(ctx))
        ctx.report_timing(LIT_BALL_TIMING, (time.monotonic() - now) * 1000.0)
