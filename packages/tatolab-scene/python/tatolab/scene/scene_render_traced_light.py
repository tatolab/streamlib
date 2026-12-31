# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a Scene Render finds with rays, through the one scene they are traced through: the shadows of
its rect and disk lights, and the light its surfaces bounce onto each other."""

from __future__ import annotations

from typing import Any

from tatolab.sdk import log

from .scene_render_bent_meshes_posed import BentMeshesPosed
from .scene_render_frame_passes import FramePass
from .scene_render_traced_bounce import TracedBounce
from .scene_render_traced_scene import TRACED_USAGE, TracedScene
from .scene_render_traced_shadows import TracedShadows


class TracedLight:
    """The scene the rays are traced through, and what they find."""

    def __init__(self, gpu: Any, frame_gpu: Any) -> None:
        """The graphics kernels come from the full access `gpu`, and the compute kernels from the
        limited access `frame_gpu`, which alone creates them."""
        self._scene = TracedScene()
        self.shadows = TracedShadows(gpu, frame_gpu, self._scene)
        self.bounce = TracedBounce(gpu, frame_gpu)
        self._bent = BentMeshesPosed(frame_gpu) if self.shadows.served else None
        self._warned = False
        #: Whether this frame's rays find every shadow of the rect and disk lights that the picture shows.
        self.finds_every_shadow = False

    @property
    def vertex_usage(self) -> "list[str]":
        """What the drawing's vertex buffer is used as."""
        return ["vertex", TRACED_USAGE] if self.shadows.served else ["vertex"]

    def follow(self, gpu: Any, textures: Any, vertices: Any, copies: Any, casting: bool, bouncing: bool) -> "set[str]":
        """Have this frame's rays meet what `textures` draws, from the geometry buffer `vertices`,
        and its `copies`, for the lights' shadows while they are `casting` them and for the bounced
        light while the picture is `bouncing` it; the part of the frame tracing the shadows draws, where
        there are any to trace. A GPU
        without room for the scene leaves the lights the shadows of the atlas and the bounced light to
        the scan of the picture, warning once."""
        self.bounce.let_go()
        self.finds_every_shadow = False
        if self._bent is None:
            return set()
        casting = self.shadows.has_lights_to_trace(textures) and casting
        bouncing = bouncing and self.bounce.served and self._scene.casters_of(textures).are_every_mesh
        if not casting and not bouncing:
            self._hold_nothing()
            return set()
        try:
            moved = self._scene.follow(gpu, textures, vertices, copies)
            moved |= self._bent.follow(gpu, textures, self._scene.casters_of(textures), self._scene.structure)
            if bouncing:
                self.bounce.follow(gpu, textures, self._scene, self._bent.corners(gpu))
        except RuntimeError as refusal:
            self._hold_nothing()
            if not self._warned:
                self._warned = True
                log.warning(f"Scene Render traces no shadows or bounced light: {refusal}")
            return set()
        if not casting or self._scene.structure is None:
            return set()
        self.shadows.follow(moved)
        self.finds_every_shadow = self._scene.holds_every_caster
        return {TracedShadows.PART}

    def _hold_nothing(self) -> None:
        self._scene.let_go()
        if self._bent is not None:
            self._bent.let_go()

    def passes(self, scene_bindings: "dict[str, Any]") -> "list[FramePass]":
        """The passes having the rays meet the bent meshes at this frame's pose, ahead of every pass that
        traces them; `scene_bindings` what the draws of the scene read."""
        return [] if self._bent is None else self._bent.passes(scene_bindings)

    @property
    def enabled(self) -> "dict[str, bool]":
        """Whether this frame runs them."""
        return {} if self._bent is None else self._bent.enabled

    def drawn(self, shadows: bool, bounced_light: bool) -> None:
        """A frame was drawn, with its traced `shadows` and its `bounced_light` or without, and is the one
        before the next."""
        self.shadows.drawn(shadows)
        self.bounce.drawn(bounced_light)
        if self._bent is not None:
            self._bent.drawn()
