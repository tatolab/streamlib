# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The cameras that follow a world's bodies, moved a step at a time with them."""

from __future__ import annotations

import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass

from tatolab.scene.scene_state import AddedCamera

from .chase_camera import ChaseCameraState
from .game_rules import GameWorld, Numbers3, Turn

#: How much further than its speed takes it a body goes in one step, against how far behind it the
#: camera is, where it was put somewhere else rather than moved there.
PUT_ELSEWHERE = 0.5


def _plus(one: Numbers3, other: Numbers3, times: float = 1.0) -> Numbers3:
    return one[0] + other[0] * times, one[1] + other[1] * times, one[2] + other[2] * times


def _dot(one: Numbers3, other: Numbers3) -> float:
    return one[0] * other[0] + one[1] * other[1] + one[2] * other[2]


def _cross(one: Numbers3, other: Numbers3) -> Numbers3:
    return (
        one[1] * other[2] - one[2] * other[1], one[2] * other[0] - one[0] * other[2], one[0] * other[1] - one[1] * other[0]
    )


def _along(vector: Numbers3) -> "Numbers3 | None":
    """A vector made 1 long, or `None` for one too short to point anywhere."""
    length = math.sqrt(_dot(vector, vector))
    return None if length < 1e-4 else (vector[0] / length, vector[1] / length, vector[2] / length)


def _turned(turn: Turn, vector: Numbers3) -> Numbers3:
    axis, w = (turn[0], turn[1], turn[2]), turn[3]
    twice = _cross(axis, vector)
    twice = (2.0 * twice[0], 2.0 * twice[1], 2.0 * twice[2])
    return _plus(_plus(vector, twice, w), _cross(axis, twice))


def _level(vector: Numbers3, up: Numbers3) -> "Numbers3 | None":
    """Which way a vector points over level ground."""
    return _along(_plus(vector, up, -_dot(vector, up)))


def _a_way_over_level_ground(up: Numbers3) -> Numbers3:
    return _level((0.0, 0.0, -1.0), up) or _level((1.0, 0.0, 0.0), up) or (1.0, 0.0, 0.0)


@dataclass(frozen=True)
class _Stance:
    """Which way a camera looks over level ground, and how high it takes its body to be."""

    way: Numbers3
    height: float


class _ChasingCamera:
    """One camera behind one body."""

    def __init__(self, position: Numbers3, turn: Turn, faces: Numbers3, up: Numbers3) -> None:
        self._faces, self._up = faces, up
        self._stand_behind(position, turn)

    def _stand_behind(self, position: Numbers3, turn: Turn) -> None:
        way = _level(_turned(turn, self._faces), self._up) or _a_way_over_level_ground(self._up)
        self._body_at = position
        self._now = self._a_step_ago = _Stance(way, _dot(position, self._up))

    def follow(self, position: Numbers3, turn: Turn, velocity: Numbers3, camera: ChaseCameraState, step: float) -> None:
        """Take one step after the body, now at `position`."""
        went = _plus(position, self._body_at, -1.0)
        by_its_speed = 2.0 * step * math.sqrt(_dot(velocity, velocity))
        if math.sqrt(_dot(went, went)) > PUT_ELSEWHERE * camera.behind + by_its_speed:
            self._stand_behind(position, turn)
            return
        self._body_at, self._a_step_ago = position, self._now
        share = 1.0 if camera.swings_in <= 0.0 else 1.0 - math.exp(-step / camera.swings_in)
        # A body on its nose faces nowhere over level ground, and the camera stays as it is.
        faces = _level(_turned(turn, self._faces), self._up) or self._now.way
        way = _plus(self._now.way, _plus(faces, self._now.way, -1.0), share)
        if share < 1.0 and _dot(faces, self._now.way) < -0.999:
            # Turned right around, neither side is nearer, so it starts to one.
            way = _plus(way, _cross(self._up, faces), share)
        height = self._now.height + (_dot(position, self._up) - self._now.height) * share
        self._now = _Stance(_along(way) or self._now.way, height)

    def placement(self, position: Numbers3, camera: ChaseCameraState, fraction: float) -> "tuple[float, ...]":
        """Where the camera stands with its body drawn at `position`, `fraction` of the way from a
        step ago to now, as a `Transform`'s 16 numbers."""
        before, now, up = self._a_step_ago, self._now, self._up
        way = _along(_plus(before.way, _plus(now.way, before.way, -1.0), fraction)) or now.way
        height = before.height + (now.height - before.height) * fraction
        body = _plus(position, up, height - _dot(position, up))
        stands = _plus(_plus(body, way, -camera.behind), up, camera.above)
        # A camera faces down its own -Z.
        backward = _along(_plus(stands, _plus(body, up, camera.looks_above), -1.0)) or (-way[0], -way[1], -way[2])
        right = _along(_cross(up, backward)) or _cross(way, up)
        above = _cross(backward, right)
        rows = (number for axis in range(3) for number in (right[axis], above[axis], backward[axis], stands[axis]))
        return (*rows, 0.0, 0.0, 0.0, 1.0)


class ChasingCameras:
    """The cameras of one world."""

    def __init__(self, up: Numbers3, faces_of: "Callable[[str], Numbers3]") -> None:
        self._up, self._faces_of = _along(up) or (0.0, 1.0, 0.0), faces_of
        self._wanted: "tuple[ChaseCameraState, ...]" = ()
        self._following: "dict[tuple[str, str], _ChasingCamera]" = {}
        #: Why some of them follow nothing.
        self.why_not: "list[str]" = []

    def stand_by(self, up: Numbers3) -> None:
        """Take another way for up, cutting to where each camera then stands."""
        up = _along(up) or (0.0, 1.0, 0.0)
        if up != self._up:
            self._up, self._following, self._wanted = up, {}, ()

    def follow_as(self, wanted: "Sequence[ChaseCameraState]", world: GameWorld) -> None:
        """Take up the cameras wired in now."""
        if tuple(wanted) == self._wanted:
            return
        self._wanted, self.why_not = tuple(wanted), []
        following: "dict[tuple[str, str], _ChasingCamera]" = {}
        for camera in self._wanted:
            try:
                body = world.bodies[camera.body]
            except KeyError as why:
                self.why_not.append(f"the camera {camera.name} follows nothing: {why.args[0]}")
                continue
            key = (camera.node, body.path)
            following[key] = self._following.get(key) or _ChasingCamera(
                body.position, body.turn, self._faces_of(body.path), self._up
            )
        self._following = following

    def take_step(self, world: GameWorld) -> None:
        for camera, chasing, path in self._each(world):
            body = world.bodies[path]
            chasing.follow(body.position, body.turn, body.velocity, camera, world.dt)

    def added(
        self, world: GameWorld, drawn_at: "Callable[[str], Numbers3]", fraction: float
    ) -> "tuple[AddedCamera, ...]":
        """Each camera where it is drawn, its body drawn where `drawn_at` says."""
        return tuple(
            AddedCamera(
                camera.name, chasing.placement(drawn_at(path), camera, fraction), camera.field_of_view, camera.node
            )
            for camera, chasing, path in self._each(world)
        )

    def _each(self, world: GameWorld) -> "list[tuple[ChaseCameraState, _ChasingCamera, str]]":
        each: "list[tuple[ChaseCameraState, _ChasingCamera, str]]" = []
        for camera in self._wanted:
            if camera.body in world.bodies:
                path = world.bodies[camera.body].path
                each.append((camera, self._following[camera.node, path], path))
        return each
