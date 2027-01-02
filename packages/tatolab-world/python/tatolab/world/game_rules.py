# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A project's own rules for a world: a Python file with a `start(world)` and a `step(world)`, and
what they read and change."""

from __future__ import annotations

import copy
import math
import random
import traceback
from collections.abc import Callable, Collection, Mapping
from dataclasses import dataclass, field
from pathlib import Path
from types import CodeType
from typing import Any

from tatolab.scene.scene_state import SoundPlayed

from . import _world_native

type Numbers3 = tuple[float, float, float]
type Turn = tuple[float, float, float, float]


class WorldBody:
    """A body of the world, as the rules read and move it. Lengths are the scene's units, and a
    turn is a quaternion's x, y, z and w."""

    def __init__(self, bodies: _world_native.RigidBodies, path: str, sounds: "Collection[str]" = ()) -> None:
        self._bodies = bodies
        self._sounds = sounds
        #: How each of its sounds the rules play is played, by its path in the scene.
        self.sounds_played: "dict[str, SoundPlayed]" = {}
        #: Its object's path in the scene.
        self.path = path
        #: The last part of its path.
        self.name = path.rsplit("/", 1)[1]
        #: Whether its brake lights are on.
        self.brake_lights_on = False

    def __deepcopy__(self, memo: Any) -> "WorldBody":
        """Itself, so the rules' state may hold one when the world is saved."""
        return self

    def __repr__(self) -> str:
        return f"WorldBody({self.path!r})"

    @property
    def position(self) -> Numbers3:
        """Where its middle is. Setting it puts it there at once; one the rules move is carried
        there over the step, pushing what is in its way."""
        return self._bodies.placed_at(self.path)[0]

    @position.setter
    def position(self, position: Numbers3) -> None:
        self._bodies.place(self.path, position, self.turn)

    @property
    def turn(self) -> Turn:
        """How it is turned."""
        return self._bodies.placed_at(self.path)[1]

    def place(self, position: Numbers3, turn: Turn) -> None:
        """Move and turn it at once."""
        self._bodies.place(self.path, position, turn)

    @property
    def velocity(self) -> Numbers3:
        """How fast it moves, a second."""
        return self._bodies.velocity(self.path)

    @velocity.setter
    def velocity(self, velocity: Numbers3) -> None:
        self._bodies.set_velocity(self.path, velocity)

    @property
    def spin(self) -> Numbers3:
        """How fast it turns about each axis, in radians a second."""
        return self._bodies.spin(self.path)

    @spin.setter
    def spin(self, spin: Numbers3) -> None:
        self._bodies.set_spin(self.path, spin)

    def drive(
        self, force: float = 0.0, steer: float = 0.0, brake: float = 0.0, brake_lights: "bool | None" = None
    ) -> None:
        """Push one on wheels ahead by `force`, back where it is below 0, turn its front wheels
        `steer` radians to the right, and hold it back by `brake`. Its brake lights are on while
        `brake` is above 0, or as `brake_lights` says, such as off for a car that only coasts. They
        last until the next `drive`. Forces are a mass times a change of speed each second, newtons
        in meters and kilograms."""
        self._bodies.drive(self.path, force=force, steer=steer, brake=brake)
        self.brake_lights_on = brake > 0.0 if brake_lights is None else brake_lights

    def play(self, sound: str, gain: float = 1.0, pace: "float | None" = None) -> None:
        """Play one of its sounds, a `SpatialAudio` under it named by its path from it, `gain` loud
        in place of its own gain, 0 for silent, and where it loops `pace` times as fast as its file,
        its pitch as much higher. With no `pace` it goes with the scene's time. It lasts until the
        next `play` of that sound. Raises `KeyError` for a sound it does not have, and `ValueError`
        for a gain or a pace that is not finite."""
        if sound not in self._sounds:
            raise KeyError(f"{self.name} has no sound {sound}; it has {', '.join(self._sounds) or 'none'}")
        if not math.isfinite(gain) or (pace is not None and not math.isfinite(pace)):
            raise ValueError(f"the gain {gain} or the pace {pace} of {sound} is not finite")
        path = f"{self.path}/{sound}"
        self.sounds_played[path] = SoundPlayed(path, float(gain), None if pace is None else float(pace))

    @property
    def g_force(self) -> float:
        """The force it feels, in g, over the last 20th of a second: 1 at rest on the ground, 0 as
        it falls, and many as it crashes. One physics does not move feels none. A g is 9.81 of the
        scene's units a second each second, as in a scene in meters."""
        return self._bodies.felt_g(self.path)

    def push(self, impulse: Numbers3, at: "Numbers3 | None" = None) -> None:
        """Change its speed at once by `impulse` over its mass, at a point of the world or at its
        middle. Push by a force times `world.dt` at each step for a steady force."""
        self._bodies.push(self.path, impulse, at)


def the_path_named(name: str, paths: "Collection[str]") -> str:
    """The one of `paths` that is `name`, or whose last name it is. Raises `KeyError` saying why
    there is none."""
    if name in paths:
        return name
    named = [path for path in paths if path.rsplit("/", 1)[1] == name]
    if len(named) == 1:
        return named[0]
    if named:
        raise KeyError(f"{len(named)} bodies are named {name}; name one by its path, such as {named[0]}")
    there = ", ".join(dict.fromkeys(path.rsplit("/", 1)[1] for path in paths)) or "none"
    raise KeyError(f"the world has no body {name}; it has {there}")


class BodiesByName(Mapping[str, WorldBody]):
    """Each body by its path, or by its name where no other has it."""

    def __init__(self, bodies: "list[WorldBody]") -> None:
        self._by_path = {body.path: body for body in bodies}
        # Each name asked for and the body it is of, as the rules ask for the same at each step.
        self._asked_for = dict(self._by_path)

    def __getitem__(self, name: str) -> WorldBody:
        if name not in self._asked_for:
            self._asked_for[name] = self._by_path[the_path_named(name, self._by_path)]
        return self._asked_for[name]

    def __iter__(self) -> Any:
        return iter(self._by_path)

    def __len__(self) -> int:
        return len(self._by_path)


@dataclass(frozen=True)
class Hit:
    """Two bodies that came to touch, and how hard: a mass times the change of its speed."""

    first: WorldBody
    second: WorldBody
    impulse: float

    def other_than(self, name: str) -> "WorldBody | None":
        """What the body of this name or path hit, or `None` where it is in no part of this hit."""
        if name in (self.first.name, self.first.path):
            return self.second
        return self.first if name in (self.second.name, self.second.path) else None


@dataclass
class PlayerAction:
    """A named action of one player at one step."""

    #: Whether it was pressed since the step before.
    pressed: bool = False
    #: Whether it was let go since the step before.
    released: bool = False
    #: Whether it is down.
    held: bool = False
    #: How far it is pushed, such as a throttle's 0 to 1.
    amount: float = 0.0


@dataclass(frozen=True)
class SavedWorld:
    """A world as it was, for `GameWorld.restore`."""

    world: "GameWorld" = field(repr=False)
    bodies: bytes = field(repr=False)
    with_brake_lights_on: "frozenset[str]"
    sounds_played: "dict[str, dict[str, SoundPlayed]]" = field(repr=False)
    state: "dict[str, Any]" = field(repr=False)
    score: float
    randomness: Any = field(repr=False)


class GameWorld:
    """What the rules of a world read and change, one step at a time."""

    def __init__(
        self, bodies: _world_native.RigidBodies, sounds_by_path: "Mapping[str, Collection[str]]", steps_per_second: int
    ) -> None:
        self._bodies = bodies
        self._actions: "dict[tuple[str, int], PlayerAction]" = {}
        #: Each body, by its name or its path.
        self.bodies = BodiesByName([WorldBody(bodies, path, sounds) for path, sounds in sounds_by_path.items()])
        #: How long one step is, in seconds.
        self.dt = 1.0 / steps_per_second
        #: Whatever the rules keep from step to step; a reset empties it.
        self.state: "dict[str, Any]" = {}
        self._score = 0.0
        #: Chance that falls the same way after each reset.
        self.random = random.Random(0)
        #: What came to touch in the step before.
        self.hits: "list[Hit]" = []

    @property
    def score(self) -> float:
        """The score, which the World node sends on."""
        return self._score

    @score.setter
    def score(self, score: float) -> None:
        self._score = float(score)

    @property
    def step(self) -> int:
        """How many steps the world has taken."""
        return self._bodies.steps_taken

    @property
    def time(self) -> float:
        """How long the world has run, in its own seconds."""
        return self.step * self.dt

    def clear_way(self, start: Numbers3, end: Numbers3, radius: float) -> float:
        """How much of the way from `start` to `end` a ball of this `radius` goes before it meets a
        body nothing moves, such as a wall: 1 for all of it."""
        return self._bodies.clear_way(start, end, radius)

    def action(self, name: str, player: int = 1) -> PlayerAction:
        """The action `name` of a player, still where none is wired."""
        return self._actions.get((name, player)) or PlayerAction()

    def with_brake_lights_on(self) -> "frozenset[str]":
        """The paths of the bodies whose brake lights are on."""
        return frozenset(path for path, body in self.bodies.items() if body.brake_lights_on)

    def save(self) -> SavedWorld:
        """The world as it is now, such as at a checkpoint."""
        sounds_played = {path: dict(body.sounds_played) for path, body in self.bodies.items()}
        return SavedWorld(
            self, self._bodies.save(), self.with_brake_lights_on(), sounds_played, copy.deepcopy(self.state), self.score,
            self.random.getstate(),
        )

    def restore(self, saved: SavedWorld) -> None:
        """Go back to what `save` answered since this world started. Raises `ValueError` for a
        save from before it was reset."""
        if saved.world is not self:
            raise ValueError("the save is of the world before it started over")
        self._bodies.restore(saved.bodies)
        for path, body in self.bodies.items():
            body.brake_lights_on = path in saved.with_brake_lights_on
            body.sounds_played = dict(saved.sounds_played[path])
        self.state, self.score = copy.deepcopy(saved.state), saved.score
        self.random.setstate(saved.randomness)
        self.hits = self._hits_of_the_last_step()

    def _hits_of_the_last_step(self) -> "list[Hit]":
        return [Hit(self.bodies[first], self.bodies[second], impulse) for first, second, impulse in self._bodies.hits()]

    def take_step(self, actions: "dict[tuple[str, int], PlayerAction]", rules: "RulesFile | None") -> "list[Hit]":
        """Run the rules, then move and collide the bodies by one step, and say what hit."""
        self._actions = actions
        if rules is not None:
            rules.run("step", self)
        self._bodies.step()
        self.hits = self._hits_of_the_last_step()
        return self.hits


class RulesFile:
    """The rules a project's Python file holds, followed as the file changes. A file that fails
    runs no more until it changes or the world starts over."""

    def __init__(self, project_directory: str) -> None:
        self._project = Path(project_directory).resolve()
        self._name = ""
        self._changed_at: "tuple[int, int] | None" = None
        self._code: "CodeType | None" = None
        # What the file's own code holds, made anew for each world.
        self._held: "dict[str, Any]" = {}
        self._started = False
        #: Why the rules do not run, or `None` while they do.
        self.failure: "str | None" = None

    def follow(self, name: str) -> bool:
        """Read the file `name` names by its path inside the project, where it is new or changed.
        Answers whether the world is to start over: for another file, or one whose `start` has not
        run to its end. An edit of rules that started goes on in the world as it is."""
        name = name.strip()
        another = name != self._name
        if another:
            self._name, self._changed_at = name, None
            self._read_as(None, None)
        if not name:
            return another
        try:
            path = (self._project / name).resolve()
            if not path.is_relative_to(self._project):
                raise ValueError(f"the rules {name} are not inside the project")
            status = path.stat()
            changed_at = (status.st_mtime_ns, status.st_size)
            if changed_at == self._changed_at:
                return another
            text = path.read_text(encoding="utf-8")
        except (OSError, ValueError) as why:
            self._changed_at = None
            self._read_as(None, f"the rules {name} cannot be read: {why}")
            return another
        self._changed_at = changed_at
        try:
            self._read_as(compile(text, self._file, "exec", dont_inherit=True), None)
        except (SyntaxError, ValueError) as why:
            self._read_as(None, None)
            self._failed(why)
            return another
        if not self._started:
            return True
        self._run_the_file()
        return another

    def start(self, world: GameWorld) -> None:
        """Run the file and its `start` for a world that starts, trying again rules that failed
        in the world before."""
        self._started = False
        if self._code is None:
            return
        self.failure = None
        self._run_the_file()
        self.run("start", world)
        self._started = self.failure is None

    def run(self, function: str, world: GameWorld) -> None:
        """Run a function of the file, where it has one and has not failed."""
        rule: "Callable[[GameWorld], Any] | None" = self._held.get(function)
        if self.failure is None and callable(rule):
            self._guarded(lambda: rule(world))

    @property
    def _file(self) -> str:
        return str(self._project / self._name)

    def _read_as(self, code: "CodeType | None", failure: "str | None") -> None:
        self._code, self._held, self.failure = code, {}, failure

    def _run_the_file(self) -> None:
        code = self._code
        assert code is not None
        held: "dict[str, Any]" = {"__name__": Path(self._name).stem, "__file__": self._file}
        self._held = held
        self._guarded(lambda: exec(code, held))
        if self.failure is None and not any(callable(held.get(each)) for each in ("start", "step")):
            self.failure = f"the rules {self._name} hold no `def start(world):` and no `def step(world):`"

    def _guarded(self, rule: "Callable[[], Any]") -> None:
        """Run the project's own code, whatever it raises said and not raised."""
        try:
            rule()
        except (Exception, SystemExit) as why:
            self._failed(why)

    def _failed(self, why: BaseException) -> None:
        if isinstance(why, SyntaxError):
            line = why.lineno
        else:
            lines = [each.lineno for each in traceback.extract_tb(why.__traceback__) if each.filename == self._file]
            line = lines[-1] if lines else None
        where = self._name if line is None else f"{self._name}, line {line}"
        self.failure = f"the rules stopped at {where}: {type(why).__name__}: {why}"
