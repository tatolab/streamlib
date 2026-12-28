# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a Scene Render's editor view reports as picked: the prim drawn at a point of the view, or a
copy of an instanced object asked for by its place among them, whichever was asked for last."""

from __future__ import annotations

from collections.abc import Callable, Sequence
from typing import Any

from tatolab.sdk import Vector3

from .scene_render_instances import CopiesDrawn, CopyPicked
from .scene_render_opened_stage import PrimOfANode


class PickedInTheView:
    """The last thing picked of one opened stage."""

    def __init__(self) -> None:
        self._point_taken: "Vector3 | None" = None
        self._copy_taken: "tuple[str, int] | None" = None
        # The pick's request number, the path picked and the copy of an instanced object it is.
        self._picked: "tuple[float, str | None, CopyPicked | None] | None" = None

    def forget(self) -> None:
        """Forget what was picked, as another stage opens."""
        self.__init__()

    def forget_the_copy(self) -> None:
        """Forget which copy was picked, as another stage opens, whose copies are numbered anew."""
        self._copy_taken = None
        if self._picked is not None and self._picked[2] is not None:
            self._picked = None

    def take_up(
        self,
        point: "Vector3 | None",
        copy_asked: "tuple[str | None, int | None]",
        copies: CopiesDrawn,
        nodes: "Sequence[PrimOfANode]",
        mesh_drawn_at: "Callable[[Vector3], tuple[str | None, int | None]]",
    ) -> None:
        """Pick what `mesh_drawn_at` finds at `point`, and the copy `copy_asked` names by its
        object's path and its place, each once it is asked for anew. A pick that raises is not
        taken, so the next frame picks again."""
        path, place = copy_asked
        asked = None if path is None or place is None else (path, place)
        if asked is None:
            self._copy_taken = None
        elif asked != self._copy_taken:
            copy = copies.copy_picked(nodes, *asked)
            # Its object may not be drawn yet, so a later frame asks again.
            if copy is not None:
                self._copy_taken, self._picked = asked, (0, asked[0], copy)
        if point is not None and point != self._point_taken:
            path, place = mesh_drawn_at(point)
            self._point_taken, self._picked = point, (point.z, path, copies.copy_picked(nodes, path, place))
            # A copy asked for before and still not drawn no longer takes this pick's place.
            self._copy_taken = asked

    def reported(
        self, copies: CopiesDrawn, placement_of: "Callable[[str | None], dict[str, Any]]"
    ) -> "dict[str, Any] | None":
        """What was picked as this frame draws it, or `None` while nothing was."""
        if self._picked is None:
            return None
        request, path, copy = self._picked
        return {"request": request, **placement_of(path), **(copies.report_of(copy) if copy is not None else {})}
