# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light each surface scattered the frame before, kept for this frame's passes that read the
light a surface sends any way: the color pass draws it beside the light reaching the eye, its
highlights left out, since a highlight is seen from the camera alone, and it is copied in after
each frame's passes with the view it was drawn through."""

from __future__ import annotations

from typing import Any

from tatolab.stream import log

from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, SCATTERED_LIGHT_FORMAT, PassTargets

#: The name the scattered light of the frame before is kept under.
SCATTERED_LIGHT_KEPT = "scattered light kept"
SCATTERED_LIGHT_KEPT_TARGETS = {SCATTERED_LIGHT_KEPT: (SCATTERED_LIGHT_FORMAT, DRAWN_AND_READ_USAGE)}


class ScatteredLightOfTheFrameBefore:
    """The scattered light of the frame before and the view it was drawn through, held only while
    a pass reads it."""

    def __init__(self) -> None:
        self.kept = PassTargets(SCATTERED_LIGHT_KEPT_TARGETS)
        # The view the light kept was drawn through, `None` while it holds no frame before, and
        # this frame's, which it is from the frame this frame's light is copied in.
        self._viewed_before: Any = None
        self._planned_view: Any = None
        self._refused_at: "tuple[int, int] | None" = None

    def the_frame_before(self, extent: "tuple[int, int]") -> "tuple[Any, Any] | None":
        """The scattered light kept at `extent` and the view it was drawn through; `None` where
        none is kept at that size."""
        if self._viewed_before is None or self.kept.size != extent:
            return None
        return self.kept[SCATTERED_LIGHT_KEPT], self._viewed_before

    def keep_this_frames(
        self, gpu: Any, scattered_light: Any, extent: "tuple[int, int]", view: Any
    ) -> "list[tuple[Any, Any]]":
        """The copy keeping `scattered_light`, drawn through `view`, for the next frame; none,
        warning once for the size, where the GPU refuses the picture."""
        held_at = self.kept.size
        try:
            self.kept.fit(gpu, *extent)
        except RuntimeError as refusal:
            if self._refused_at != extent:
                self._refused_at = extent
                log.warning(
                    f"Scene Render draws without reflections, which read the frame before's light, at "
                    f"{extent[0]}x{extent[1]}: {refusal}"
                )
            self.let_go()
            return []
        self._refused_at = None
        if held_at != extent:
            self._viewed_before = None
        self._planned_view = view
        return [(scattered_light.surface_id, self.kept[SCATTERED_LIGHT_KEPT])]

    def drawn(self) -> None:
        """This frame's passes were drawn: the light copied after them is the frame before from
        now on. A frame planned but never drawn changes nothing."""
        if self._planned_view is not None:
            self._viewed_before = self._planned_view
            self._planned_view = None

    def let_go(self) -> None:
        """Let go of the light kept, while no pass reads it."""
        self.kept.close()
        self._viewed_before = None
        self._planned_view = None
