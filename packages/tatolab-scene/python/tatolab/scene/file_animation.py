# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A scene file's own animation as a node plays it: how far along it is, on the project's clock,
which the node sends down the scene wire for a Scene Render to draw the file at."""

from __future__ import annotations

import math
import time

from tatolab.sdk import OutputPin, performance

from . import _native
from .scene_render_opened_stage import OpenedStage
from .scene_state import SceneState

NANOSECONDS_PER_SECOND = 1_000_000_000

#: When a file's animation starts and ends, in seconds on the file's own time line.
type AnimationSpan = tuple[float, float]

#: How often how far along the animation is and its length are sent while neither changes, so
#: what starts reading them then, such as Tato Studio's Properties, has them within that.
SENT_AGAIN_AFTER_SECONDS = 0.5

_GLTF_EXTENSIONS = (".gltf", ".glb")


def animation_span_of(path: str) -> "AnimationSpan | None":
    """When the animation of the scene file at `path` starts and ends, `None` for a file that
    animates nothing a renderer draws. Raises `ValueError` for a file that does not read."""
    if path.lower().endswith(_GLTF_EXTENSIONS):
        length = _native.gltf_animation_length(path)
        return None if length is None else (0.0, length)
    return OpenedStage(SceneState(path)).stage.animation_span()


class FileAnimation:
    """One file's animation, played on the clock its node looks at it by."""

    def __init__(self) -> None:
        self._span: "AnimationSpan | None" = None
        self._last_looked_at_ns: "int | None" = None
        self._begun = False
        #: How far into the animation it is, in seconds from its start.
        self.position = 0.0
        self._sent: "tuple[float, float] | None" = None
        self._sent_at = -math.inf

    @property
    def length(self) -> float:
        """How long the animation is, in seconds; 0 for a file with none."""
        return 0.0 if self._span is None else self._span[1] - self._span[0]

    def of(self, span: "AnimationSpan | None") -> None:
        """Play the animation `span` spans from now on, from its start where it is another."""
        if span != self._span:
            self._span, self.position, self._begun = span, 0.0, False

    def look(self, now_ns: int, play: bool, speed: float, loop: bool, time: "float | None") -> "float | None":
        """Where on the file's time line it is drawn at `now_ns`, in seconds, or `None` for the
        file as it rests, until it first plays. `time`, where given, is how far in it is;
        otherwise it goes on at `speed` while it plays, and stays where it is while it does not. How far
        in it is goes into a recording too: given again as the `time`, it is drawn there again."""
        last, self._last_looked_at_ns = self._last_looked_at_ns, now_ns
        if self._span is None:
            return None
        if time is not None:
            self.position = self._within(time, loop)
            self._begun = True
        elif play:
            if self._begun and last is not None:
                self.position = self._within(
                    self.position + speed * (now_ns - last) / NANOSECONDS_PER_SECOND, loop
                )
            self._begun = True
        if not self._begun:
            return None
        performance.report_value("animation time", self.position)
        return self._span[0] + self.position

    def _within(self, seconds: float, loop: bool) -> float:
        """`seconds` within the animation: round again past either end where it loops, else held
        there."""
        length = self.length
        if 0.0 <= seconds <= length:
            return seconds
        if not loop or length <= 0.0:
            return min(max(seconds, 0.0), length)
        return math.fmod(math.fmod(seconds, length) + length, length)

    def send(self, animation_time: "OutputPin[float]", animation_length: "OutputPin[float]") -> None:
        """Sends how far along the animation is and how long it is, when either changes, and again
        every `SENT_AGAIN_AFTER_SECONDS`, project time held or not."""
        now = time.monotonic()
        if (self.position, self.length) == self._sent and now - self._sent_at < SENT_AGAIN_AFTER_SECONDS:
            return
        self._sent, self._sent_at = (self.position, self.length), now
        animation_time.write(self.position)
        animation_length.write(self.length)
