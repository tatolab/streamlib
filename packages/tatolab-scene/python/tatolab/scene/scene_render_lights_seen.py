# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Where each light of the scene drawn is, as an editor draws a gizmo on it: a light has no surface
of its own to see or to click."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from . import _native


class LightsSeen:
    """The lights of the drawing last looked at."""

    def __init__(self) -> None:
        self._of: "_native.DrawingTextures | None" = None
        self._reported: "list[dict[str, Any]]" = []

    def reported(
        self, drawing_textures: "_native.DrawingTextures", placement_of: "Callable[[str], dict[str, Any]]"
    ) -> "list[dict[str, Any]]":
        """Each light of `drawing_textures` that is not hidden, with its kind and where `placement_of` places it, worked
        out once a drawing: a light that moves makes another."""
        if self._of is not drawing_textures:
            hidden = set(drawing_textures.hidden_lights)
            placed = [{"kind": kind, **placement_of(path)} for path, kind in drawing_textures.lights if path not in hidden]
            self._of, self._reported = drawing_textures, [light for light in placed if light["pivot"] is not None]
        return self._reported
