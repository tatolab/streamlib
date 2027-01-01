# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The World node: moves the scene's bodies by physics and by a project's own rules, on a steady
step, and passes the scene on."""

from __future__ import annotations

import os
from dataclasses import dataclass, replace
from typing import Annotated, Any, Callable

from tatolab.scene.scene_state import AddedObject, SceneState
from tatolab.sdk import (
    Description,
    Input,
    InputPin,
    NumberRange,
    OutputPin,
    PinGroup,
    PinMeaning,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Trigger,
    Vector3,
    node,
)

from . import _world_native
from .bodies_of_the_scene import BodiesOfTheScene, FoundBody, ObjectsMoved, differ_in_more_than_their_feel
from .body_state import BodyState
from .game_rules import GameWorld, RulesFile
from .player_actions import ActionsOfThePlayers, WiredAction
from .steady_steps import NANOSECONDS_PER_SECOND, SteadySteps

#: How long ago a reset may have been made and still start the world at its own time. One stamped
#: longer ago, or later than now, was stamped by another clock.
LATEST_A_RESET_ARRIVES_NS = NANOSECONDS_PER_SECOND // 4


@dataclass(frozen=True)
class WiredBody:
    """One element of a World's `bodies`."""

    body: Annotated[
        BodyState | None, PinMeaning("a body"), Description("A Body node's `body`")
    ] = None


class StartedWorld:
    """A world from its start: its bodies where the scene has them, its rules and its steps."""

    def __init__(
        self,
        found: "tuple[FoundBody, ...]",
        ctx: RuntimeContextLimitedAccess,
        steps_per_second: int,
        gravity: "tuple[float, float, float]",
        steps: SteadySteps,
    ) -> None:
        self.found, self.steps_per_second = found, steps_per_second
        self.steps = steps
        self._bodies = _world_native.RigidBodies(steps_per_second, gravity)
        self._gravity = gravity
        #: Why some of the bodies are in no part of it.
        self.refused: "list[str]" = []
        taken: "list[FoundBody]" = []
        for each in found:
            body = each.body
            try:
                self._bodies.add(
                    each.path, body.moved_by, body.shape, each.size, each.position, each.turn,
                    mass=body.mass, friction=body.friction, bounce=body.bounce,
                )
                taken.append(each)
            except ValueError as why:
                self.refused.append(f"{each.path} is no body: {why}")
        self.game = GameWorld(self._bodies, [each.path for each in taken], steps_per_second)
        self._objects = ObjectsMoved(taken, ctx.node_name, ctx.node_uuid)

    def take_up_the_feel_of(self, found: "tuple[FoundBody, ...]") -> None:
        """Give each body the mass, friction and bounce it has in `found`, the same bodies."""
        self.refused = []
        for was, now in zip(self.found, found):
            if was.body != now.body and now.path in self.game.bodies:
                try:
                    self._bodies.retune(
                        now.path, mass=now.body.mass, friction=now.body.friction, bounce=now.body.bounce
                    )
                except ValueError as why:
                    self.refused.append(f"{now.path} stays as it was: {why}")
        self.found = found

    def pulled_by(self, gravity: "tuple[float, float, float]") -> None:
        if gravity != self._gravity:
            self._bodies.set_gravity(gravity)
            self._gravity = gravity

    def drawn_in(self, scene: SceneState) -> SceneState:
        """`scene` with each body drawn between its last two steps, where the world's time is."""
        return self._objects.in_the_scene(
            scene, self._bodies.placed_between_steps(self.steps.fraction_of_the_next)
        )


def _but_where_objects_are(scene: SceneState) -> "tuple[AddedObject, ...]":
    """The objects nodes add to `scene`, less where they are now and how they look, which change as
    a world runs and make no other bodies of them."""
    return tuple(replace(each, placement=None, drives=(), animated_at=None, material=None) for each in scene.added)


@node.meta(
    category="Logic",
    description=(
        "Run a game or a simulation: move the objects of a scene by physics and by your own rules, "
        "and pass the scene on. Link a Scene node's `stage`, or a Model's, to `scene`, a Body "
        "node's `body` to one of `bodies` for each object that collides, and `stage` on to a Scene "
        "Render.\n\n"
        "`rules` is a Python file in the project, such as `rules/race.py`, with a "
        "`def start(world):` run as the world starts and a `def step(world):` run at each step. "
        "They read and change `world.bodies[\"Car\"]` (`position`, `velocity`, `push(...)`), "
        "`world.action(\"jump\", player=1)` (`pressed`, `released`, `held`, `amount`), "
        "`world.hits`, `world.score`, `world.time`, `world.dt`, `world.random` and "
        "`world.state`, a dict of your own. Keep what lasts from step to step there: a change to the "
        "file takes effect as the world runs, and runs the rest of the file again.\n\n"
        "The world takes `steps_per_second` steps each second at any frame rate, and the picture is "
        "drawn between the last two, so the same presses at the same times end the same way. "
        "`speed` slows it down, speeds it up, or with 0 pauses it, and nothing else of the project "
        "waits for it. `reset` starts it over exactly.\n\n"
        "Each World keeps its own bodies, rules, score and time, so a project can hold several."
    ),
)
@node(execution="continuous")
def World(
    *,
    scene: InputPin[
        Annotated[SceneState, StreamDelivery("newest"), Description("The scene whose objects it moves")]
    ],
    bodies: PinGroup[WiredBody],
    actions: PinGroup[WiredAction],
    rules: Input[
        Annotated[str, Description("A Python file of the project with the rules, such as `rules/race.py`")]
    ] = Input(""),
    reset: InputPin[Annotated[Trigger, Description("Starts the world over")]],
    speed: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0),
            Description("How fast its time goes: 1 as the project's, 0.5 in slow motion, 0 paused"),
        ]
    ] = Input(1.0),
    gravity: Input[
        Annotated[Vector3, Description("How much faster things fall each second, in the scene's units")]
    ] = Input(Vector3(0.0, -9.81, 0.0)),
    steps_per_second: Input[
        Annotated[
            int,
            NumberRange(minimum=10, maximum=1000),
            Description("How many steps it takes each second; more is finer and costs more"),
        ]
    ] = Input(120),
    stage: OutputPin[
        Annotated[SceneState, Description("The scene with its bodies where the world moved them")]
    ],
    score: OutputPin[Annotated[float, Description("The score the rules keep")]],
    hit: OutputPin[Annotated[Trigger, Description("Fires at each step two bodies come to touch")]],
    hit_strength: OutputPin[
        Annotated[float, Description("How hard the hardest hit of that step was: a mass times a change of speed")]
    ],
    step: OutputPin[Annotated[int, Description("How many steps the world has taken since it started")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Takes the steps due at each look, and sends the newest scene on with the bodies moved."""
    newest: "SceneState | None" = None
    found_in = BodiesOfTheScene()
    found: "tuple[FoundBody, ...]" = ()
    # What the bodies were found in and for: the scene's file and Body nodes, its added objects,
    # and those again less where they are.
    found_for: Any = None
    # Where each added object stood as the world started, by its name and part.
    stood_at: "dict[tuple[str, str | None], tuple[float, ...] | None]" = {}
    why_not: "list[str]" = []
    world: "StartedWorld | None" = None
    rules_file: "RulesFile | None" = None
    players = ActionsOfThePlayers()
    not_ready: "str | None" = None

    def find_the_bodies(arrived: SceneState, *, as_it_starts: bool) -> None:
        """Find the bodies where the scene or the Body nodes changed, or, for a world about to
        start, where anything of the scene has moved since."""
        nonlocal found, found_for, why_not
        wanted = tuple(each.body for each in bodies.get() if each.body is not None)
        try:
            changed_at = os.stat(arrived.source).st_mtime
        except OSError:
            changed_at = None
        read_from = (arrived.source, changed_at, arrived.overrides, wanted)
        objects = arrived.added if as_it_starts else _but_where_objects_are(arrived)
        if found_for is not None and found_for[0] == read_from and objects == found_for[1 if as_it_starts else 2]:
            return
        found_for = (read_from, arrived.added, _but_where_objects_are(arrived))
        if as_it_starts:
            stood_at.clear()
        as_started = replace(arrived, added=tuple(
            replace(each, placement=stood_at.setdefault((each.name, each.part), each.placement))
            for each in arrived.added
        ))
        try:
            found, why_not = found_in.find(as_started, changed_at, wanted)
        except ValueError as why:
            why_not = [f"the scene does not open: {why}"]

    def say_what_is_wrong(ctx: RuntimeContextLimitedAccess, why: "str | None") -> None:
        nonlocal not_ready
        if why == not_ready:
            return
        not_ready = why
        if why is None:
            ctx.report_ready()
        else:
            ctx.report_not_ready(why)

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest, world, rules_file
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        now_ns = ctx.time if ctx.tick is None else ctx.tick.time_ns
        starts_at_ns: "int | None" = None
        while (made := reset.read_message()) is not None:
            in_time = now_ns - LATEST_A_RESET_ARRIVES_NS <= made.timestamp_ns <= now_ns
            starts_at_ns = made.timestamp_ns if in_time else now_ns
        players.read(actions.get())
        if newest is None:
            say_what_is_wrong(ctx, "World has no scene. To fix: link a Scene node's `stage` to `scene`")
            return
        if rules_file is None:
            rules_file = RulesFile(ctx.project_directory)
        if rules_file.follow(rules.get()) and starts_at_ns is None:
            starts_at_ns = now_ns
        find_the_bodies(newest, as_it_starts=starts_at_ns is not None)
        pull = gravity.get()
        pulled_by = (pull.x, pull.y, pull.z)
        per_second = max(steps_per_second.get(), 1)
        if (
            world is None or starts_at_ns is not None or world.steps_per_second != per_second
            or differ_in_more_than_their_feel(world.found, found)
        ):
            starts_at_ns = now_ns if starts_at_ns is None else starts_at_ns
            players.start_over(starts_at_ns)
            world = StartedWorld(found, ctx, per_second, pulled_by, SteadySteps(per_second, starts_at_ns, speed.get()))
            rules_file.start(world.game)
        elif world.found != found:
            world.take_up_the_feel_of(found)
        world.pulled_by(pulled_by)
        # Each node of a stepped project finishes each of its steps, so there none are dropped.
        live = ctx.project_clock.mode != "stepped"
        for _ in range(world.steps.due(now_ns, speed.get(), at_most_caught_up=live)):
            world.steps.taken += 1
            at_ns = world.steps.project_time_of(world.steps.taken)
            hits = world.game.take_step(players.at_the_step(at_ns), rules_file)
            if hits:
                hit_strength.write(max(each.impulse for each in hits), at_ns)
                hit.write(True, at_ns)
        stage.write(world.drawn_in(newest))
        score.write(world.game.score, now_ns)
        step.write(world.game.step, now_ns)
        wrong = [*why_not, *world.refused, *([] if rules_file.failure is None else [rules_file.failure])]
        say_what_is_wrong(ctx, f"World runs without part of it: {'; '.join(wrong)}" if wrong else None)

    return each_look
