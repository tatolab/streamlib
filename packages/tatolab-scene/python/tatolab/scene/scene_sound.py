# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Scene Sound node: plays the sounds placed in the scene on the scene wire as its camera hears them, as Scene
Render draws what it sees."""

from __future__ import annotations

from dataclasses import replace
from typing import Annotated, Callable

import numpy
from tatolab.sdk import (
    Audio,
    Description,
    Input,
    InputPin,
    NumberRange,
    NumberUnit,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    log,
    node,
)

from . import _native
from .scene_render_opened_stage import OpenedStage
from .scene_sound_clock import SceneSoundClock
from .scene_sound_heard import SceneSoundHeard
from .scene_state import SceneState
from .sound_bands import SAMPLE_RATE

#: How many samples each block it writes holds.
BLOCK = 480

#: How many blocks behind real time it may fall, as while it reads a scene's files, before it leaves the gap out.
MOST_BLOCKS_OF_CATCH_UP = 8

NANOSECONDS_PER_SECOND = 1_000_000_000


class SoundOfTheScene:
    """The sound of the newest state on the scene wire, a block at a time."""

    def __init__(self) -> None:
        self._clock = SceneSoundClock()
        self._opened: "OpenedStage | None" = None
        self._heard: "SceneSoundHeard | None" = None
        self._camera_named = ""
        # The state last taken up, sound or not, less what is not heard.
        self._taken_up: "SceneState | None" = None
        # The next block, when it was heard before the stage changed, and where the scene was in it.
        self._ahead: "tuple[numpy.ndarray, float, bool] | None" = None
        self._told: "set[str]" = set()

    def take_up(self, state: SceneState, camera: str, now: float) -> None:
        """Hear `state` through `camera` from now on. Raises `ValueError` for a scene that does not open, once."""
        self._clock.arrived(state.animated_at, now)
        self._take_up_the_stage(state, camera, now)
        if self._heard is not None:
            self._heard.play(state.sounds)

    def _take_up_the_stage(self, state: SceneState, camera: str, now: float) -> None:
        # Where a file's animation has things is looked up as it is heard, between states too.
        silent_left_out = replace(
            state, animated_at=None, lights=(), materials=(), copies=(), pictures=(), particles=(), sounds=()
        )
        if silent_left_out == self._taken_up and camera == self._camera_named:
            return
        self._taken_up = silent_left_out
        opened, heard = self._opened, self._heard
        if opened is None or heard is None or opened.state.source != state.source:
            self._ahead = None
            self._opened = self._heard = None
            opened = OpenedStage(silent_left_out)
            opened.follow(silent_left_out)
            self._opened = opened
            self._hear(opened, camera, None)
            return
        changed = opened.values_alone_changed_by(silent_left_out)
        # What is hidden is silent, so other sounds may be heard once anything hides or shows.
        only_moves = changed is not None and all(attribute != "visibility" for _, attribute in changed)
        if changed is not None and only_moves and camera == self._camera_named:
            opened.follow(silent_left_out)
            heard.moved(prim for prim, _ in changed)
            return
        if self._ahead is None:
            self._ahead = self._next_of(heard, now)
        opened.follow(silent_left_out)
        if camera == self._camera_named and heard.camera_path == self._camera_of(opened, camera) and heard.holds_the_sounds_of_its_stage():
            heard.moved()
            return
        self._hear(opened, camera, heard)

    def _camera_of(self, opened: OpenedStage, named: str) -> "str | None":
        first = _native.first_visible_camera(opened.stage)
        if not named:
            return first
        try:
            opened.stage.world_transform_at(named, 0.0)
        except ValueError:
            self._tell(
                f"Scene Sound finds no camera at {named}, so it listens from {first or 'the origin of the scene'}. "
                "To fix: set `camera` to a camera of the scene, or empty it for the first"
            )
            return first
        return named

    def _tell(self, warning: str) -> None:
        if warning not in self._told:
            self._told.add(warning)
            log.warning(warning)

    def _hear(self, opened: OpenedStage, camera: str, before: "SceneSoundHeard | None") -> None:
        self._camera_named = camera
        self._heard = SceneSoundHeard(
            opened.stage,
            self._camera_of(opened, camera),
            cannot_read=lambda file, why: self._tell(f"Scene Sound leaves out the sound {file}: {why}"),
            files=None if before is None else before.files,
        )

    def _next_of(self, heard: SceneSoundHeard, now: float) -> "tuple[numpy.ndarray, float, bool]":
        seconds, still = self._clock.next(now, BLOCK / SAMPLE_RATE)
        return heard.block(seconds, BLOCK, held=still), seconds, still

    def next_block(self, now: float, volume: float, echo: float, full_volume_within: float) -> numpy.ndarray:
        """The next `BLOCK` samples, left and right, for the time `now`; silence with no scene."""
        heard = self._heard
        if heard is None:
            return numpy.zeros((2, BLOCK), numpy.float32)
        was_new = heard.is_new
        heard.volume, heard.echo, heard.full_volume_within = volume, echo, full_volume_within
        if self._ahead is None:
            return self._next_of(heard, now)[0]
        (samples, seconds, still), self._ahead = self._ahead, None
        if not was_new:
            return samples
        # The sounds are others, so those before fade out as these fade in.
        fades = numpy.linspace(1.0, 0.0, BLOCK, endpoint=False, dtype=numpy.float32)
        return samples * fades + heard.block(seconds, BLOCK, held=still)


@node.meta(
    category="Audio",
    description=(
        "Play the sounds placed in the scene as its camera hears them: louder as it nears one, first in the ear that "
        "is closer, higher in pitch as they come together and lower as they part, and duller from behind and from "
        "far away.\n\n"
        "Link a Scene node's `stage`, or another node's of the scene wire, to its `scene`, and its `audio` on to a "
        "Speaker. The sounds are the scene file's `SpatialAudio` prims, each an MP3 or a WAV file: one under a "
        "car's prim goes where the car does. A prim's `gain` may change over time, `playbackMode` says whether it "
        "loops, and one with the `auralMode` `nonSpatial` is heard as it was recorded.\n\n"
        "It follows the scene's animation, at the speed it plays at. While that stands still, or goes backward, "
        "only the sounds that loop all through the scene are heard. The copies an Instances node adds, and what is "
        "inside an instance, are silent.\n\n"
        "A World on the scene wire may play a sound of its bodies louder or faster, such as a car's engine, whose "
        "pitch then rises with its speed."
    ),
)
@node(execution="continuous", interval_ms=5)
def SceneSound(
    *,
    scene: InputPin[
        Annotated[SceneState, StreamDelivery("newest"), Description("The scene to hear; silence with nothing linked")]
    ],
    camera: Input[
        Annotated[
            str,
            Description(
                "The path of the scene's camera to listen from, as `/World/Camera`; empty for the first visible one. "
                "A scene without a camera is heard from its origin."
            ),
        ]
    ] = Input(""),
    volume: Input[
        Annotated[float, NumberRange(minimum=0.0, maximum=8.0), Description("How loud it all is; 1 as the files are")]
    ] = Input(1.0),
    echo: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=1.0),
            Description("How much the sounds echo, as between the walls of a street: 0 for none, as in an open field"),
        ]
    ] = Input(0.3),
    full_volume_within: Input[
        Annotated[
            float,
            NumberRange(minimum=0.01),
            NumberUnit("m"),
            Description(
                "How near a sound is as loud as its file; twice as far away it is half as loud. A prim's own "
                "`tatolab:audio:fullVolumeWithin` goes before it"
            ),
        ]
    ] = Input(1.0),
    audio: OutputPin[Annotated[Audio, Description("The scene's sound, in stereo at 48 kHz; best on headphones")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes a block of 10 milliseconds each time one is due by the project's clock."""
    sound = SoundOfTheScene()
    newest: "SceneState | None" = None
    run_began_at_ns: "int | None" = None
    # The stream's index of this run's first sample, counting those a gap left out.
    first_of_this_run = 0
    written = 0

    def follow_the_scene(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal newest
        arrived = scene.read()
        if isinstance(arrived, SceneState):
            newest = arrived
        if newest is None:
            return
        try:
            sound.take_up(newest, camera.get(), ctx.time / NANOSECONDS_PER_SECOND)
        except ValueError as refusal:
            log.warning(f"Scene Sound cannot open the scene {newest.source}: {refusal}")

    def each_look(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal run_began_at_ns, first_of_this_run, written
        follow_the_scene(ctx)
        now_ns = ctx.time
        began_at_ns = now_ns if run_began_at_ns is None else run_began_at_ns
        owed = (now_ns - began_at_ns) * SAMPLE_RATE // NANOSECONDS_PER_SECOND
        if owed - written > MOST_BLOCKS_OF_CATCH_UP * BLOCK:
            first_of_this_run += owed
            began_at_ns, written, owed = now_ns, 0, 0
        run_began_at_ns = began_at_ns
        while written + BLOCK <= owed:
            stamp_ns = began_at_ns + written * NANOSECONDS_PER_SECOND // SAMPLE_RATE
            audio.write(
                sound.next_block(
                    stamp_ns / NANOSECONDS_PER_SECOND, volume.get(), echo.get(), full_volume_within.get()
                ),
                timestamp_ns=stamp_ns,
                start_sample=first_of_this_run + written,
                sample_rate=SAMPLE_RATE,
            )
            written += BLOCK

    return each_look
