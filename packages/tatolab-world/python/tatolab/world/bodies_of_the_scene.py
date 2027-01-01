# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The objects of a scene Body nodes name, measured where they stand, and the scene with them where
a world moved them."""

from __future__ import annotations

from dataclasses import dataclass, replace
from typing import Any, Sequence

import numpy
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_state import AddedObject, SceneState

from .body_state import BodyState

#: The ending of a path naming each object right under another.
EACH_UNDER_IT = "/*"

#: The thinnest a body is, in the scene's units, as a flat ground has no height of its own.
THINNEST = 0.01

type Placed = tuple[str, tuple[float, float, float], tuple[float, float, float, float]]


@dataclass(frozen=True)
class FoundBody:
    """An object of the scene as it starts: its path, where its middle stands and how it is turned,
    and how large it is."""

    path: str
    body: BodyState
    position: "tuple[float, float, float]"
    turn: "tuple[float, float, float, float]"
    size: "tuple[float, float, float]"
    #: The transforms, 16 numbers row by row, that go before and after the body's own to give the
    #: object's placement.
    before: "tuple[float, ...]"
    after: "tuple[float, ...]"
    #: The object of the scene wire that places it, by its name and part, or `None` where none does.
    placed_by: "tuple[str, str | None] | None"


def _as_turned(placed: "numpy.ndarray[Any, Any]") -> "tuple[numpy.ndarray[Any, Any], numpy.ndarray[Any, Any]]":
    """The rotation of a transform and how long it makes each axis. A mirrored one is turned as
    though its X were not."""
    lengths = numpy.linalg.norm(placed[:3, :3], axis=0)
    if not numpy.all(lengths > 0.0):
        raise ValueError("it is scaled to nothing")
    x, y = placed[:3, 0] / lengths[0], placed[:3, 1]
    y = y - x * (x @ y)
    flat = float(numpy.linalg.norm(y))
    if flat <= 0.0:
        raise ValueError("it is flattened by its transform")
    y = y / flat
    z = numpy.cross(x, y)
    if z @ placed[:3, 2] < 0.0:
        x, z = -x, -z
        z = numpy.cross(x, y)
    return numpy.stack([x, y, z], axis=1), lengths


def _quaternion_of(turned: "numpy.ndarray[Any, Any]") -> "tuple[float, float, float, float]":
    """A rotation as a quaternion's x, y, z and w."""
    m = turned
    squares = numpy.array([
        1 + m[0, 0] - m[1, 1] - m[2, 2],
        1 - m[0, 0] + m[1, 1] - m[2, 2],
        1 - m[0, 0] - m[1, 1] + m[2, 2],
        1 + m[0, 0] + m[1, 1] + m[2, 2],
    ])
    # Worked out from its largest part, which is never near 0.
    largest = int(numpy.argmax(squares))
    rows = [
        (squares[0], m[0, 1] + m[1, 0], m[0, 2] + m[2, 0], m[2, 1] - m[1, 2]),
        (m[0, 1] + m[1, 0], squares[1], m[1, 2] + m[2, 1], m[0, 2] - m[2, 0]),
        (m[0, 2] + m[2, 0], m[1, 2] + m[2, 1], squares[2], m[1, 0] - m[0, 1]),
        (m[2, 1] - m[1, 2], m[0, 2] - m[2, 0], m[1, 0] - m[0, 1], squares[3]),
    ]
    x, y, z, w = (float(part) for part in numpy.array(rows[largest]) / (2.0 * numpy.sqrt(squares[largest])))
    return x, y, z, w


def _transforms_of(placed: "Sequence[Placed]") -> "numpy.ndarray[Any, Any]":
    """Each position and quaternion as a 4 by 4 transform."""
    x, y, z, w = numpy.array([turn for _, _, turn in placed]).T
    transforms = numpy.zeros((len(placed), 4, 4))
    transforms[:, 0, :3] = numpy.stack([1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)], axis=1)
    transforms[:, 1, :3] = numpy.stack([2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)], axis=1)
    transforms[:, 2, :3] = numpy.stack([2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)], axis=1)
    transforms[:, :3, 3] = [position for _, position, _ in placed]
    transforms[:, 3, 3] = 1.0
    return transforms


class BodiesOfTheScene:
    """The bodies found in the newest scene, its stage kept open so an edit opens nothing again."""

    def __init__(self) -> None:
        self._opened: "OpenedStage | None" = None
        self._opened_from: "tuple[str, float | None] | None" = None

    def find(
        self, scene: SceneState, changed_at: "float | None", bodies: "Sequence[BodyState]"
    ) -> "tuple[tuple[FoundBody, ...], list[str]]":
        """Each object `bodies` name in `scene`, whose file last changed at `changed_at`, and why
        each of the others is no body. Raises `ValueError` for a scene that does not open."""
        file = (scene.source, changed_at)
        if self._opened is None or self._opened_from != file:
            self._opened = None
            self._opened = OpenedStage(SceneState(scene.source, scene.overrides))
            self._opened_from = file
        self._opened.follow(SceneState(scene.source, scene.overrides, scene.added))
        stage = self._opened.stage
        prims = [path for path, _ in stage.prims()]
        placed_by = {
            prim["path"]: (added.name, added.part)
            for prim, added in zip(self._opened.prims_of_the_nodes, scene.added)
            if prim["is_its"] != "copies"
        }
        found: "dict[str, FoundBody]" = {}
        why_not: "list[str]" = []
        for body in bodies:
            if not body.object:
                continue
            if body.object.endswith(EACH_UNDER_IT):
                above = body.object.removesuffix("*")
                paths = [
                    path for path in prims
                    if path.startswith(above) and "/" not in path[len(above) :] and stage.own_box_of(path) is not None
                ]
            else:
                paths = [body.object] if body.object in prims else []
            if not paths:
                why_not.append(f"the scene draws no {body.object}. To fix: set the Body's `object` to one it has")
            for path in paths:
                try:
                    found[path] = self._measured(path, body, placed_by.get(path))
                except ValueError as why:
                    why_not.append(f"{path} is no body: {why}")
        for path in sorted(found):
            above = next((other for other in found if path.startswith(other + "/")), None)
            if above is not None and found[above].body.moved_by != "nothing":
                del found[path]
                why_not.append(f"{path} is no body: it is part of {above}, which moves it")
        return tuple(found[path] for path in sorted(found)), why_not

    def _measured(self, path: str, body: BodyState, placed_by: "tuple[str, str | None] | None") -> FoundBody:
        assert self._opened is not None
        stage = self._opened.stage
        placed = numpy.array(stage.world_transform_at(path, 0.0)).reshape(4, 4)
        above = path.rsplit("/", 1)[0]
        above_it = numpy.array(stage.world_transform_at(above, 0.0)).reshape(4, 4) if above else numpy.eye(4)
        turned, lengths = _as_turned(placed)
        box = stage.own_box_of(path)
        if box is None and body.size is None:
            raise ValueError("it draws nothing to be as large as. To fix: give the Body a `size`")
        lowest, highest = (numpy.array(corner) for corner in box or ((0.0,) * 3, (0.0,) * 3))
        size = numpy.array(body.size) if body.size is not None else (highest - lowest) * lengths
        middle = placed @ numpy.array([*(lowest + highest) / 2.0, 1.0])
        starts = numpy.eye(4)
        starts[:3, :3], starts[:3, 3] = turned, middle[:3]
        try:
            before, after = numpy.linalg.inv(above_it), numpy.linalg.inv(starts) @ placed
        except numpy.linalg.LinAlgError:
            raise ValueError("what it is under is scaled to nothing") from None
        x, y, z = (float(number) for number in middle[:3])
        wide, tall, deep = (max(float(side), THINNEST) for side in size)
        return FoundBody(
            path, body, (x, y, z), _quaternion_of(turned), (wide, tall, deep),
            tuple(float(number) for number in before.flat), tuple(float(number) for number in after.flat), placed_by,
        )


def differ_in_more_than_their_feel(found: "Sequence[FoundBody]", other: "Sequence[FoundBody]") -> bool:
    """Whether two findings are of other bodies, or the same ones of another shape or place: more
    than the mass, friction and bounce a world takes up as it runs."""

    def but_their_feel(bodies: "Sequence[FoundBody]") -> "list[FoundBody]":
        return [replace(each, body=replace(each.body, mass=1.0, friction=0.0, bounce=0.0)) for each in bodies]

    return but_their_feel(found) != but_their_feel(other)


class ObjectsMoved:
    """The bodies a world moves, as the scene it passes on places them."""

    def __init__(self, found: "Sequence[FoundBody]", node_name: str, node_uuid: str) -> None:
        self._moving = [each for each in found if each.body.moved_by != "nothing"]
        self._node_name, self._node_uuid = node_name, node_uuid
        self._before = numpy.array([each.before for each in self._moving]).reshape(-1, 4, 4)
        self._after = numpy.array([each.after for each in self._moving]).reshape(-1, 4, 4)

    def in_the_scene(self, scene: SceneState, placed: "Sequence[Placed]") -> SceneState:
        """`scene` with each moving body's object where `placed` has the body, by its path."""
        if not self._moving:
            return scene
        by_path = {each[0]: each for each in placed}
        at = _transforms_of([by_path[each.path] for each in self._moving])
        placements = (self._before @ at @ self._after).reshape(-1, 16).tolist()
        already_placed: "dict[tuple[str, str | None], tuple[float, ...]]" = {}
        parts: "list[AddedObject]" = []
        for each, numbers in zip(self._moving, placements):
            if each.placed_by is not None:
                already_placed[each.placed_by] = tuple(numbers)
            else:
                name = f"{self._node_name} {each.path}"
                parts.append(AddedObject(name, "", tuple(numbers), part=each.path, node=self._node_uuid))
        added = (
            replace(object_, placement=already_placed[key]) if (key := (object_.name, object_.part)) in already_placed
            else object_
            for object_ in scene.added
        )
        return replace(scene, added=(*added, *parts))
