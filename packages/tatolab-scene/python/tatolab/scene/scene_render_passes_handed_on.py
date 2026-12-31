# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Passes handed from one frame's plan to the next while they are drawn with the same.

A frame program compares each pass made anew with the one before, however little of it changed. The
passes handed on are the very same objects, which it takes at a glance: what they were made from is
compared once for all of them, and only the bytes of their per-frame values and which of its candidates
each choice takes are written over those they hold."""

from __future__ import annotations

from typing import Any, Callable

from .scene_render_frame_passes import FramePass
from .scene_render_frame_program import Choice, PerFrame


def _with_markers_of_its_own(value: Any) -> Any:
    """`value` with each marker a frame may change replaced by one no other pass holds."""
    if isinstance(value, PerFrame):
        return PerFrame(value.data)
    if isinstance(value, Choice):
        return Choice(value.candidates, value.chosen)
    if isinstance(value, dict):
        return {name: _with_markers_of_its_own(each) for name, each in value.items()}
    if type(value) in (list, tuple):
        return type(value)(map(_with_markers_of_its_own, value))
    return value


def _are_alike(held: Any, now: Any, markers: "list[tuple[Any, Any]]") -> bool:
    """Whether a pass drawn with `now` is declared as with `held`: the same objects and plain values, in
    whichever dicts and lists hold them, each marker of `held` noted in `markers` beside that of `now`."""
    if held is now:
        return True
    if type(held) is not type(now):
        return False
    if isinstance(now, dict):
        return held.keys() == now.keys() and all(_are_alike(held[name], each, markers) for name, each in now.items())
    if isinstance(now, (list, tuple)):
        return len(held) == len(now) and all(_are_alike(one, other, markers) for one, other in zip(held, now))
    if isinstance(now, PerFrame):
        markers.append((held, now))
        return len(held.data) == len(now.data)
    if isinstance(now, Choice):
        markers.append((held, now))
        return _are_alike(held.candidates, now.candidates, markers)
    return isinstance(now, (int, float, str)) and held == now


class PassesHandedOn:
    """The passes made last, and what they were made from."""

    def __init__(self) -> None:
        self._made: "tuple[Any, list[FramePass]] | None" = None

    def of(self, drawn_with: Any, make: "Callable[[Any], list[FramePass]]") -> "list[FramePass]":
        """The passes `make` makes of `drawn_with`, which must be all it reads that may change: those made
        last where they were made from the same but for its markers."""
        markers: "list[tuple[Any, Any]]" = []
        if self._made is not None and _are_alike(self._made[0], drawn_with, markers):
            for held, now in markers:
                if isinstance(now, PerFrame):
                    held.data = now.data
                else:
                    held.chosen = now.chosen
            return self._made[1]
        drawn_with = _with_markers_of_its_own(drawn_with)
        self._made = drawn_with, make(drawn_with)
        return self._made[1]
