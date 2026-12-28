# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a pass is given, and whether that is what it was given the frame before: a pass made with the
same holds, so its frame program does."""

from __future__ import annotations

from typing import Any

from .scene_render_frame_program import Choice, ExtentOf, HistoryView
from .scene_render_images import CLAMPED_IMAGES_BINDING, IMAGES_BINDING


def with_images(bindings: "dict[str, Any]", read: "list[int] | None") -> "dict[str, Any]":
    """`bindings`, of the scene's images those of the indices `read` alone, or all for `None`: a scene
    has hundreds, and each one bound costs every draw binding it time."""
    images = bindings[IMAGES_BINDING]
    bound = {at: images[at] for at in (range(len(images)) if read is None else read) if at < len(images)}
    return {**bindings, IMAGES_BINDING: bound, CLAMPED_IMAGES_BINDING: bound}


def contents_of(value: Any) -> "tuple[Any, ...] | None":
    """What `value` holds where it is a list or a choice, whose contents may change under it."""
    if isinstance(value, Choice):
        return value.candidates
    return tuple(value) if isinstance(value, (list, tuple)) else None


def is_the_same(before: "tuple[Any, tuple[Any, ...] | None]", value: Any) -> bool:
    """Whether a pass given `value` is what one given what `before` holds is, beside the frame's own
    choice: a plain value by what it is, a list or a choice by what it holds, and all else by itself."""
    held, contents = before
    if contents is not None:
        now = contents_of(value)
        return type(held) is type(value) and now is not None and len(now) == len(contents) and all(map(_alike, contents, now))
    return _alike(held, value)


def _alike(held: Any, value: Any) -> bool:
    return held is value or (type(held) is type(value) and isinstance(held, _KNOWN_BY_THEIR_VALUE) and held == value)


#: What a pass takes for what it is rather than as an object of the frame's.
_KNOWN_BY_THEIR_VALUE = (bytes, str, int, float, ExtentOf, HistoryView)
