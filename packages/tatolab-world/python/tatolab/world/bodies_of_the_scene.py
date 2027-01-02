# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The objects of a scene Body nodes name, measured where they stand, and the scene with them where
a world moved them."""

from __future__ import annotations

import itertools
from dataclasses import dataclass, field, replace
from fnmatch import fnmatchcase
from typing import Any, Collection, Sequence

import numpy
from tatolab.scene.scene_render_opened_stage import OpenedStage
from tatolab.scene.scene_state import AddedObject, SceneState

from .body_state import BodyState

#: Each way a body faces, along its own axes.
FACING: "dict[str, tuple[float, float, float]]" = {
    "-z": (0.0, 0.0, -1.0), "+z": (0.0, 0.0, 1.0), "-x": (-1.0, 0.0, 0.0), "+x": (1.0, 0.0, 0.0),
}

#: The prims that hold a shape of their own rather than what is under them alone.
DRAWN_THEMSELVES = frozenset(("Mesh", "Cube", "Sphere", "Cylinder", "Cone", "Capsule", "Plane"))

#: How much of a wheel's radius the body on it stays clear of the ground by.
CLEARANCE_PER_RADIUS = 0.4

#: How large a brake light that is out is drawn beside a lit one. Hidden, it would have the whole scene
#: laid out anew each time.
OUT_PER_LIT = 0.01

#: What a world takes up of a body as it runs, left out.
NO_FEEL: "dict[str, Any]" = {"mass": 1.0, "friction": 0.0, "bounce": 0.0}

#: The thinnest a body is, in the scene's units, as a flat ground has no height of its own.
THINNEST = 0.01

#: The lowest and the highest corner of a box.
type _Box = tuple[tuple[float, float, float], tuple[float, float, float]]

type Placed = tuple[str, tuple[float, float, float], tuple[float, float, float, float]]


@dataclass(frozen=True)
class FoundWheel:
    """An object under a body that it rolls on: its path, where its middle is from the body's along
    the body's own axes, and its radius."""

    path: str
    middle: "tuple[float, float, float]"
    radius: float
    #: As a body's, for its place on the body.
    before: "tuple[float, ...]"
    after: "tuple[float, ...]"
    placed_by: "tuple[str, str | None] | None"


@dataclass(frozen=True)
class FoundBrakeLight:
    """An object under a body that is drawn only while it brakes: its path, and its transforms under
    what it is in, 16 numbers row by row, while it is lit and while it is out."""

    path: str
    lit: "tuple[float, ...]"
    out: "tuple[float, ...]"
    #: As a body's.
    placed_by: "tuple[str, str | None] | None"


@dataclass(frozen=True)
class FoundHeldStill:
    """An object under a body that stays on it as the scene rests: its path and its transform under
    what it is in, 16 numbers row by row."""

    path: str
    placement: "tuple[float, ...]"
    #: As a body's.
    placed_by: "tuple[str, str | None] | None"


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
    #: The way it faces, along the axes it is turned to.
    facing: "tuple[float, float, float]" = (0.0, 0.0, -1.0)
    wheels: "tuple[FoundWheel, ...]" = ()
    brake_lights: "tuple[FoundBrakeLight, ...]" = ()
    held_still: "tuple[FoundHeldStill, ...]" = ()
    #: The sounds under it, by their paths from it.
    sounds: "tuple[str, ...]" = ()
    #: The corners of the triangles of a mesh, from its middle along its own axes.
    triangles: bytes = field(default=b"", repr=False)


def _numbers_of(transform: "numpy.ndarray[Any, Any]") -> "tuple[float, ...]":
    return tuple(float(number) for number in transform.flat)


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


def but_where_objects_are(scene: SceneState) -> "tuple[AddedObject, ...]":
    """The objects nodes add to `scene`, less where they are now and how they look, which change as
    a world runs and make no other bodies of them."""
    return tuple(replace(each, placement=None, drives=(), animated_at=None, material=None) for each in scene.added)


class BodiesOfTheScene:
    """The bodies found in the newest scene, its stage kept open so an edit opens nothing again."""

    def __init__(self) -> None:
        self._opened: "OpenedStage | None" = None
        self._opened_from: "tuple[str, float | None] | None" = None
        # The prims of the stage and the box of each one measured, which no object that only moves
        # changes, and what they were read for.
        self._prims: "list[str]" = []
        self._drawn_themselves: "set[str]" = set()
        self._sounds: "list[str]" = []
        self._boxes: "dict[str, _Box | None]" = {}
        self._read_for: Any = None
        # Each body measured where the scene's added objects stood, by its path and what it is but
        # for its feel, so a mass that changes as the world runs measures nothing again.
        self._found: "dict[tuple[str, BodyState], FoundBody]" = {}
        self._found_where: Any = None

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
        read_for = (file, scene.overrides, but_where_objects_are(scene))
        if self._read_for != read_for:
            self._read_for, self._boxes = read_for, {}
            each_prim = stage.prims()
            self._prims = [path for path, _ in each_prim]
            self._drawn_themselves = {path for path, kind in each_prim if kind in DRAWN_THEMSELVES}
            self._sounds = [path for path, kind in each_prim if kind == "SpatialAudio"]
        prims = self._prims
        if self._found_where != (read_for, scene.added):
            self._found_where, self._found = (read_for, scene.added), {}
            # An object, or what is placed under it, may have moved in its box.
            moved = [prim["path"] for prim in self._opened.prims_of_the_nodes]
            self._boxes = {
                path: box for path, box in self._boxes.items() if not any(f"{each}/".startswith(f"{path}/") for each in moved)
            }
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
            if "*" in body.object.rsplit("/", 1)[-1]:
                deep = body.object.count("/")
                paths = [
                    path for path in prims
                    if path.count("/") == deep and fnmatchcase(path, body.object) and self._own_box_of(path) is not None
                ]
            else:
                paths = [body.object] if body.object in prims else []
            if not paths:
                why_not.append(f"the scene draws no {body.object}. To fix: set the Body's `object` to one it has")
            for path in paths:
                try:
                    but_its_feel = replace(body, **NO_FEEL)
                    if (path, but_its_feel) not in self._found:
                        self._found[path, but_its_feel] = self._measured(path, but_its_feel, prims, placed_by)
                    found[path] = replace(self._found[path, but_its_feel], body=body)
                except ValueError as why:
                    why_not.append(f"{path} is no body: {why}")
        for path in sorted(found):
            above = next((other for other in found if path.startswith(other + "/")), None)
            if above is not None and found[above].body.moved_by != "nothing":
                del found[path]
                why_not.append(f"{path} is no body: it is part of {above}, which moves it")
        return tuple(found[path] for path in sorted(found)), why_not

    def _own_box_of(self, path: str) -> "_Box | None":
        assert self._opened is not None
        if path not in self._boxes:
            self._boxes[path] = self._opened.stage.own_box_of(path)
        return self._boxes[path]

    def _world_transform_of(self, path: str, time_code: float = 0.0) -> "numpy.ndarray[Any, Any]":
        assert self._opened is not None
        if not path:
            return numpy.eye(4)
        return numpy.array(self._opened.stage.world_transform_at(path, time_code)).reshape(4, 4)

    def _measured(
        self, path: str, body: BodyState, prims: "list[str]", placed_by: "dict[str, tuple[str, str | None]]"
    ) -> FoundBody:
        if body.shape == "mesh" and body.size is not None:
            raise ValueError("a mesh is as large as its object. To fix: empty the Body's `size`")
        placed = self._world_transform_of(path)
        turned, lengths = _as_turned(placed)
        facing = FACING[body.faces]
        if turned[:, 0] @ placed[:3, 0] < 0.0:
            facing = (-facing[0], facing[1], facing[2])
        rolls_on = self._wheels_named(path, body, prims)
        box = self._box_without(path, rolls_on, prims) if rolls_on else self._own_box_of(path)
        if box is None and body.size is None:
            raise ValueError("it draws nothing to be as large as. To fix: give the Body a `size`")
        lowest, highest = (numpy.array(corner) for corner in box or ((0.0,) * 3, (0.0,) * 3))
        wheels = [(wheel, *self._wheel_measured(wheel, turned @ numpy.cross(facing, (0.0, 1.0, 0.0)))) for wheel in rolls_on]
        if wheels and body.size is None:
            # The body stays off the ground the wheels stand on.
            into_it = numpy.linalg.inv(placed)
            clear = min(
                (into_it @ numpy.array([*middle, 1.0]))[1] - radius * (1.0 - CLEARANCE_PER_RADIUS) / lengths[1]
                for _, middle, radius in wheels
            )
            lowest[1] = min(max(lowest[1], clear), highest[1])
        size = numpy.array(body.size) if body.size is not None else (highest - lowest) * lengths
        middle = placed @ numpy.array([*(lowest + highest) / 2.0, 1.0])
        starts = numpy.eye(4)
        starts[:3, :3], starts[:3, 3] = turned, middle[:3]
        from_its_start = numpy.linalg.inv(starts)

        def moved_from(above: str, placement: "numpy.ndarray[Any, Any]") -> "numpy.ndarray[Any, Any]":
            """What goes before a transform in `placement` to give one in the space of `above`."""
            try:
                return numpy.linalg.inv(self._world_transform_of(above)) @ placement
            except numpy.linalg.LinAlgError:
                raise ValueError("what it is under is scaled to nothing") from None

        found_wheels: "list[FoundWheel]" = []
        for wheel, its_middle, radius in wheels:
            on_the_body = (from_its_start @ numpy.array([*its_middle, 1.0]))[:3]
            from_its_middle = numpy.eye(4)
            from_its_middle[:3, 3] = -on_the_body
            # What moves the body moves what the wheel is under alike, so the two cancel out.
            found_wheels.append(FoundWheel(
                wheel, (float(on_the_body[0]), float(on_the_body[1]), float(on_the_body[2])), radius,
                _numbers_of(moved_from(wheel.rsplit("/", 1)[0], starts)),
                _numbers_of(from_its_middle @ from_its_start @ self._world_transform_of(wheel)),
                placed_by.get(wheel),
            ))
        x, y, z = (float(number) for number in middle[:3])
        wide, tall, deep = (max(float(side), THINNEST) for side in size)
        return FoundBody(
            path, body, (x, y, z), _quaternion_of(turned), (wide, tall, deep),
            _numbers_of(moved_from(path.rsplit("/", 1)[0], numpy.eye(4))), _numbers_of(from_its_start @ placed),
            placed_by.get(path), facing, tuple(found_wheels),
            tuple(self._brake_light_found(each, placed_by) for each in self._brake_lights_named(path, body, prims)),
            tuple(
                FoundHeldStill(each, _numbers_of(moved_from(each.rsplit("/", 1)[0], self._world_transform_of(each))), placed_by.get(each))
                for each in self._held_still_named(path, body, prims)
            ),
            tuple(each.removeprefix(f"{path}/") for each in self._sounds if each.startswith(f"{path}/")),
            self._triangles_of(path, from_its_start @ placed) if body.shape == "mesh" else b"",
        )

    def _triangles_of(self, path: str, placed: "numpy.ndarray[Any, Any]") -> bytes:
        """The object's own triangles where `placed` puts them, as `RigidBodies.add` takes them."""
        assert self._opened is not None
        corners = numpy.frombuffer(self._opened.stage.own_triangles_of(path), "<f4").reshape(-1, 3)
        return (corners @ placed[:3, :3].T + placed[:3, 3]).astype("<f4").tobytes()

    def _brake_light_found(
        self, path: str, placed_by: "dict[str, tuple[str, str | None]]"
    ) -> FoundBrakeLight:
        """The brake light at `path`, lit as it is where its animation has it largest: one that plays
        its own braking may start the scene out."""
        assert self._opened is not None
        largest = max(
            self._opened.stage.own_transform_sample_times_of(path) or [0.0],
            key=lambda code: abs(float(numpy.linalg.det(self._world_transform_of(path, code)[:3, :3]))),
        )
        try:
            lit = numpy.linalg.inv(self._world_transform_of(path.rsplit("/", 1)[0], largest)) @ self._world_transform_of(path, largest)
        except numpy.linalg.LinAlgError:
            raise ValueError("what its brake light is under is scaled to nothing") from None
        out = lit @ numpy.diag([OUT_PER_LIT, OUT_PER_LIT, OUT_PER_LIT, 1.0])
        return FoundBrakeLight(path, _numbers_of(lit), _numbers_of(out), placed_by.get(path))

    def _held_still_named(self, path: str, body: BodyState, prims: "list[str]") -> "list[str]":
        """The objects under `path` the body's `held_still` name, those under another of them too."""
        named = self._objects_named(path, body.held_still, "object", "held_still", prims)
        placed = {*self._wheels_named(path, body, prims), *self._brake_lights_named(path, body, prims)}
        if twice := next((each for each in named if each in placed), None):
            raise ValueError(f"{twice} is held still and is one of its wheels or brake lights too. To fix: name it in one of them")
        return named

    def _brake_lights_named(self, path: str, body: BodyState, prims: "list[str]") -> "list[str]":
        """The objects under `path` the body's `brake_lights` name, less those under another of them."""
        named = self._topmost(self._objects_named(path, body.brake_lights, "brake light", "brake_lights", prims))
        if named and not body.wheels:
            raise ValueError("only a body on wheels brakes. To fix: name its `wheels`, or empty its `brake_lights`")
        return named

    def _wheels_named(self, path: str, body: BodyState, prims: "list[str]") -> "list[str]":
        """The objects under `path` the body's `wheels` name, less those under another of them."""
        named = self._topmost(self._objects_named(path, body.wheels, "wheel", "wheels", prims))
        if named and body.moved_by != "physics":
            raise ValueError("only a body moved by physics rolls on wheels")
        return named

    def _objects_named(self, path: str, names: str, what: str, input_name: str, prims: "list[str]") -> "list[str]":
        """The objects under `path` that `names` names."""
        named: "list[str]" = []
        for name in (each.strip() for each in names.split(",")):
            if not name:
                continue
            wanted = f"{path}/{name}"
            fit = [
                prim for prim in prims
                if fnmatchcase(prim, wanted) and prim.count("/") == wanted.count("/")
                and self._own_box_of(prim) is not None
            ]
            if not fit:
                raise ValueError(f"it draws no {what} {name}. To fix: set the Body's `{input_name}` to objects under it")
            named += fit
        return sorted(set(named))

    @staticmethod
    def _topmost(paths: "list[str]") -> "list[str]":
        """`paths` less those under another of them."""
        return [each for each in paths if not any(each.startswith(f"{other}/") for other in paths)]

    def _wheel_measured(
        self, path: str, axle: "numpy.ndarray[Any, Any]"
    ) -> "tuple[numpy.ndarray[Any, Any], float]":
        """Where the middle of a wheel turning about `axle` is in the world, and its radius."""
        box = self._own_box_of(path)
        assert box is not None
        placed = self._world_transform_of(path)
        turned, lengths = _as_turned(placed)
        lowest, highest = (numpy.array(corner) for corner in box)
        across = numpy.delete((highest - lowest) * lengths, int(numpy.argmax(numpy.abs(turned.T @ axle))))
        middle = placed @ numpy.array([*(lowest + highest) / 2.0, 1.0])
        return middle[:3], float(across.max()) / 2.0

    def _box_without(
        self, path: str, wheels: "list[str]", prims: "list[str]"
    ) -> "tuple[tuple[float, ...], tuple[float, ...]] | None":
        """The box what is drawn under `path` fills in its own space, less `wheels`."""
        into_it = numpy.linalg.inv(self._world_transform_of(path))
        corners: "list[numpy.ndarray[Any, Any]]" = []
        looking_under = [path]
        while looking_under:
            above = looking_under.pop()
            if above in self._drawn_themselves:
                # A mesh over its own wheels is measured with them.
                parts = [above]
            else:
                parts = [part for part in prims if part.rsplit("/", 1)[0] == above and part not in wheels]
            for part in parts:
                if part != above and any(wheel.startswith(f"{part}/") for wheel in wheels):
                    looking_under.append(part)
                elif (box := self._own_box_of(part)) is not None:
                    each = numpy.array([(x, y, z, 1.0) for x, y, z in itertools.product(*zip(*box))])
                    corners.append((each @ (into_it @ self._world_transform_of(part)).T)[:, :3])
        if not corners:
            return None
        every = numpy.concatenate(corners)
        return tuple(every.min(axis=0)), tuple(every.max(axis=0))


def differ_in_more_than_their_feel(found: "Sequence[FoundBody]", other: "Sequence[FoundBody]") -> bool:
    """Whether two findings are of other bodies, or the same ones of another shape or place: more
    than the mass, friction and bounce a world takes up as it runs."""

    def but_their_feel(bodies: "Sequence[FoundBody]") -> "list[FoundBody]":
        return [replace(each, body=replace(each.body, **NO_FEEL)) for each in bodies]

    return but_their_feel(found) != but_their_feel(other)


class ObjectsMoved:
    """The bodies a world moves and the parts of them it places, as the scene it passes on has them."""

    def __init__(self, found: "Sequence[FoundBody]", node_name: str, node_uuid: str) -> None:
        bodies = [each for each in found if each.body.moved_by != "nothing"]
        self._moving: "list[FoundBody | FoundWheel]" = [
            *bodies, *(wheel for each in bodies for wheel in each.wheels)
        ]
        self._brake_lights = [(each.path, light) for each in bodies for light in each.brake_lights]
        self._held_still = [(part, part.placement) for each in bodies for part in each.held_still]
        self._node_name, self._node_uuid = node_name, node_uuid
        self._before = numpy.array([each.before for each in self._moving]).reshape(-1, 4, 4)
        self._after = numpy.array([each.after for each in self._moving]).reshape(-1, 4, 4)

    def in_the_scene(
        self, scene: SceneState, placed: "Sequence[Placed]", with_brake_lights_on: "Collection[str]"
    ) -> SceneState:
        """`scene` with each moving object where `placed` has it, by its path: a body in the world,
        a wheel on its body; and the brake lights lit of those bodies `with_brake_lights_on`."""
        if not self._moving:
            return scene
        by_path = {each[0]: each for each in placed}
        at = _transforms_of([by_path[each.path] for each in self._moving])
        placements: "list[tuple[FoundBody | FoundWheel | FoundBrakeLight | FoundHeldStill, tuple[float, ...]]]" = [
            *zip(self._moving, map(tuple, (self._before @ at @ self._after).reshape(-1, 16).tolist())),
            *((light, light.lit if body in with_brake_lights_on else light.out) for body, light in self._brake_lights),
            *self._held_still,
        ]
        already_placed: "dict[tuple[str, str | None], tuple[float, ...]]" = {}
        parts: "list[AddedObject]" = []
        for each, numbers in placements:
            if each.placed_by is not None:
                already_placed[each.placed_by] = numbers
            else:
                name = f"{self._node_name} {each.path}"
                parts.append(AddedObject(name, "", numbers, None, each.path, node=self._node_uuid))
        added = (
            replace(object_, placement=already_placed[key]) if (key := (object_.name, object_.part)) in already_placed
            else object_
            for object_ in scene.added
        )
        return replace(scene, added=(*added, *parts))
