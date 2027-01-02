# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What draws a Scene Render's editor view: a frame program of its own, declared once and run each frame
from what that frame changes, as each camera's is, over the scene the node holds."""

from __future__ import annotations

from collections.abc import Callable, Mapping
from dataclasses import dataclass
from typing import Any

from tatolab.sdk import NodeOutputTextureRing, log

from .scene_render_frame_laid_out import FrameParts, ValuesAWireChanges, editor_view_light_passes, with_wired_values_per_frame
from .scene_render_frame_passes import HDR_COLOR, FinishedLight, FramePass, ProgramTargets, tone_map_pass
from .scene_render_frame_program import (
    ExtentOf,
    FramePlan,
    PerFrame,
    ProgramDeclarationRefused,
    ProgramExport,
    ProgramTextureRefused,
    SceneFrameProgram,
)
from .scene_render_push_constants import push_constants

_APART = " of the editor view"


@dataclass(frozen=True, kw_only=True)
class EditorFrame:
    """What one frame of the editor view is drawn from."""

    #: The size of its picture, and the view it is seen through.
    size: "tuple[int, int]"
    view: Any
    #: The drawing, what each draw of it takes, what lights it, and the card slots and face points it reads.
    textures: Any
    draw_arguments: "dict[str, Any]"
    lit_by: "dict[str, Any]"
    card_slots: "tuple[int, int]"
    face_point_count: int
    #: The frame each import its draws read names.
    imported: "Mapping[Any, Any]"
    #: What a draw of the whole scene takes to draw what the view may see alone, and the ranges it does by.
    in_view: "dict[str, Any]"
    ranges_in_view: Any
    exposure: float


class EditorViewDrawn:
    """Draws the editor view, each frame handing its picture on through one ring."""

    def __init__(
        self, parts: FrameParts, color_kernel: Any, tone_map_kernel: Any, kinds: "dict[str, tuple[str, list[str]]]",
        ring: NodeOutputTextureRing,
    ) -> None:
        """`kinds` are the textures its light is drawn into, each by its name."""
        self._parts, self._color_kernel, self._tone_map_kernel, self._ring = parts, color_kernel, tone_map_kernel, ring
        self._program = SceneFrameProgram(f"scene render{_APART}", _APART)
        self._program.textures_apart = _APART
        self._targets, self._picture = ProgramTargets(kinds), ProgramExport(ring)
        self._constants = (PerFrame(b""), PerFrame(b""))
        self._wired = ValuesAWireChanges()
        # The size the GPU last refused a texture of the view at, which was warned about.
        self._size_refused: "tuple[int, int] | None" = None

    def draw(self, gpu: Any, frame: EditorFrame, laid_over: "Callable[[Any, Any, Any], list[FramePass]]") -> Any:
        """The picture of `frame`, the passes `laid_over` gives for its render area, its picture and its
        targets drawn over it; `None` where the GPU refuses it, which is warned about once."""
        targets, whole, constants = self._targets, ExtentOf(), self._constants
        for part, held in enumerate(constants):
            held.data = push_constants(frame.textures, frame.view, frame.card_slots, frame.face_point_count, bool(part))
        light, enabled = editor_view_light_passes(
            gpu, self._color_kernel, self._parts, targets, whole, frame.view, frame.textures, constants,
            frame.draw_arguments, frame.lit_by, frame.in_view, frame.ranges_in_view,
        )
        self._wired.begin_a_frame()
        plan = FramePlan(
            [
                *with_wired_values_per_frame(light, self._wired),
                tone_map_pass(
                    self._tone_map_kernel, self._picture, whole, frame.exposure,
                    (FinishedLight.drawn_into(targets), targets[HDR_COLOR], 0.0),
                    self._parts.environment_light.backdrop(gpu, frame.view),
                ),
                *laid_over(whole, self._picture, targets),
            ],
            extent=frame.size,
            enabled=enabled,
            imported=dict(frame.imported),
        )
        try:
            self._program.run(gpu, plan)
        except ProgramDeclarationRefused as refusal:
            if refusal.first_for_its_structure:
                log.warning(f"Scene Render cannot draw its editor view: {refusal.reason}")
            return None
        except ProgramTextureRefused as refusal:
            if self._size_refused != frame.size:
                self._size_refused = frame.size
                log.warning(f"Scene Render cannot draw its editor view at {frame.size[0]}x{frame.size[1]}: {refusal.reason}")
            return None
        self._size_refused = None
        return self._program.exported(self._ring)
