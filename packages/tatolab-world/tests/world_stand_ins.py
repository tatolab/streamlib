# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Stand-ins for a World's pins and its project, and a scene of crates over a floor for it to move."""

from __future__ import annotations

from dataclasses import dataclass, field
from pathlib import Path
from types import SimpleNamespace
from typing import Any

from tatolab.scene import SceneState
from tatolab.sdk import Vector3

from tatolab.world import BodyState, ChaseCameraState, World
from tatolab.world.player_actions import WiredAction
from tatolab.world.world import WiredBody, WiredCamera

SECOND = 1_000_000_000


def a_box(name: str, at: "tuple[float, float, float]", size: "tuple[float, float, float]" = (1.0, 1.0, 1.0)) -> str:
    """A box mesh whose points fill 2 along each axis, sized by its own scale."""
    points = ", ".join(f"({x}, {y}, {z})" for x in (-1, 1) for y in (-1, 1) for z in (-1, 1))
    scale = tuple(side / 2.0 for side in size)
    return f"""
    def Mesh "{name}"
    {{
        point3f[] points = [{points}]
        int[] faceVertexCounts = [4, 4, 4, 4, 4, 4]
        int[] faceVertexIndices = [0, 1, 3, 2, 4, 6, 7, 5, 0, 4, 5, 1, 2, 3, 7, 6, 0, 2, 6, 4, 1, 5, 7, 3]
        double3 xformOp:translate = {at}
        float3 xformOp:scale = {scale}
        uniform token[] xformOpOrder = ["xformOp:translate", "xformOp:scale"]
    }}
"""


def a_scene_file(folder: Path, *boxes: str) -> SceneState:
    """A scene of a floor whose top is at 0 and `boxes`, all under a World moved 10 along X."""
    file = folder / "scene.usda"
    file.write_text(
        '#usda 1.0\n(\n    defaultPrim = "World"\n)\n\ndef Xform "World"\n{\n'
        "    double3 xformOp:translate = (10, 0, 0)\n"
        '    uniform token[] xformOpOrder = ["xformOp:translate"]\n'
        + a_box("Floor", (0.0, -0.5, 0.0), (100.0, 1.0, 100.0)) + "".join(boxes) + "}\n"
    )
    return SceneState(str(file))


FLOOR = BodyState("/World/Floor", moved_by="nothing")


class ValueInput:
    def __init__(self, value: Any) -> None:
        self.value = value

    def get(self) -> Any:
        return self.value


class MessageInput:
    """Messages that have arrived, each read once."""

    def __init__(self) -> None:
        self.arrived: "list[Any]" = []

    def read(self) -> Any:
        return self.arrived.pop() if self.arrived else None

    def read_message(self) -> Any:
        return self.arrived.pop(0) if self.arrived else None

    def fires_at(self, timestamp_ns: int) -> None:
        self.arrived.append(SimpleNamespace(timestamp_ns=timestamp_ns))


class RecordingOutputPin:
    def __init__(self) -> None:
        self.writes: "list[Any]" = []
        self.stamps: "list[int | None]" = []

    def write(self, value: Any, timestamp_ns: "int | None" = None) -> None:
        self.writes.append(value)
        self.stamps.append(timestamp_ns)


@dataclass
class ProjectContext:
    """A World's context, its project in `project_directory`, recording readiness."""

    project_directory: str
    node_name: str = "Game"
    node_uuid: str = "the-uuid-of-Game"
    time: int = 0
    tick: Any = None
    project_clock: Any = field(default_factory=lambda: SimpleNamespace(mode="stepped"))
    #: Why it is not ready, or `None` while it is.
    not_ready: "str | None" = None

    def report_not_ready(self, reason: str) -> None:
        self.not_ready = reason

    def report_ready(self) -> None:
        self.not_ready = None


class RunningWorld:
    """A World node over a scene, looked at by hand at times of its project."""

    def __init__(
        self, folder: Path, scene: SceneState, *bodies: BodyState, rules: str = "", actions: "tuple[str, ...]" = (),
        cameras: "tuple[ChaseCameraState, ...]" = (),
        **given: Any,
    ) -> None:
        self.ctx = ProjectContext(str(folder))
        self.rules_file = folder / "rules.py"
        if rules:
            self.rules_file.write_text(rules)
        self.scene, self.reset = MessageInput(), MessageInput()
        self.scene.arrived.append(scene)
        self.pins: "dict[str, Any]" = {
            "bodies": ValueInput(tuple(WiredBody(body) for body in bodies)),
            "actions": ValueInput(tuple(
                WiredAction(MessageInput(), MessageInput(), name, player)  # type: ignore[arg-type]
                for name in actions for player in (1, 2)
            )),
            "cameras": ValueInput(tuple(WiredCamera(camera) for camera in cameras)),
            "rules": ValueInput("rules.py" if rules else ""),
            "running": ValueInput(True),
            "speed": ValueInput(1.0),
            "gravity": ValueInput(Vector3(0.0, -9.81, 0.0)),
            "steps_per_second": ValueInput(120),
            **{name: ValueInput(value) for name, value in given.items()},
        }
        self.outputs = {name: RecordingOutputPin() for name in ("stage", "score", "hit", "hit_strength", "motion", "step")}
        self.each_look = World.__wrapped__(scene=self.scene, reset=self.reset, **self.pins, **self.outputs)

    def look(self, now_ns: int) -> SceneState:
        self.ctx.tick = SimpleNamespace(time_ns=now_ns)
        self.each_look(self.ctx)
        return self.outputs["stage"].writes[-1]

    def run(self, seconds: int, frames_per_second: int, start_ns: int = 0) -> SceneState:
        """Look at each frame from `start_ns` to `seconds` after it, both ends included."""
        for frame in range(seconds * frames_per_second + 1):
            self.look(start_ns + frame * SECOND // frames_per_second)
        return self.outputs["stage"].writes[-1]

    def action(self, name: str, player: int = 1) -> Any:
        return next(each for each in self.pins["actions"].value if (each.action, each.player) == (name, player))

    @property
    def score(self) -> float:
        return self.outputs["score"].writes[-1]

    @property
    def step(self) -> int:
        return self.outputs["step"].writes[-1]


def placed(scene: SceneState, path: str) -> "tuple[float, float, float]":
    """Where `scene` places the object at `path`, in the space of what it is under."""
    numbers = next(each.placement for each in scene.added if each.part == path)
    assert numbers is not None
    return numbers[3], numbers[7], numbers[11]
