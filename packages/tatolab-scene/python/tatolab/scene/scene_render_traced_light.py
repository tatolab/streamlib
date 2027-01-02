# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a Scene Render finds with rays, through the one scene they are traced through: the shadows of
its rect and disk lights, and the light its surfaces bounce onto each other."""

from __future__ import annotations

from typing import Any

from tatolab.sdk import log

from .scene_render_bent_meshes_posed import BentMeshesPosed
from .scene_render_frame_passes import FramePass
from .scene_render_lamps_landing import LampsLanding
from .scene_render_particles_covered import covered_kernel
from .scene_render_traced_bounce import TracedBounce
from .scene_render_traced_reflections import TracedReflections
from .scene_render_traced_scene import TRACED_USAGE, TracedScene
from .scene_render_traced_shadows import TracedShadows
from .scene_render_traced_soaked_light import TracedSoakedLight
from .scene_render_traced_surfaces import TracedSurfaces


class TracedLight:
    """The scene the rays are traced through, and what they find."""

    def __init__(self, gpu: Any, frame_gpu: Any, beside: "TracedLight | None" = None) -> None:
        """The graphics kernels come from the full access `gpu`, and the compute kernels from the
        limited access `frame_gpu`, which alone creates them. `beside` is another camera's, whose
        scene this one's rays are traced through too."""
        self._scene = TracedScene() if beside is None else beside._scene
        self.shadows = TracedShadows(gpu, frame_gpu, self._scene)
        #: What adds the lights up where rays find their shadows; `None` where no rays are traced.
        self.landing = LampsLanding(gpu) if self.shadows.served else None
        self.bounce = TracedBounce(gpu, frame_gpu)
        self.reflections = TracedReflections(gpu, frame_gpu)
        self.soaked = TracedSoakedLight(frame_gpu)
        #: The kernel finding what something stands over of the particles that fall; `None` where no rays are traced.
        self.covering_particles = covered_kernel(frame_gpu) if self.shadows.served else None
        self._surfaces = TracedSurfaces() if beside is None else beside._surfaces
        if beside is None:
            self._bent = BentMeshesPosed(frame_gpu) if self.shadows.served else None
        else:
            self._bent = beside._bent
            self.shadows.nothing_traced = beside.shadows.nothing_traced
        self._warned = False
        #: Whether this frame's rays find every shadow of the rect and disk lights that the picture shows.
        self.finds_every_shadow = False

    @property
    def vertex_usage(self) -> "list[str]":
        """What the drawing's vertex buffer is used as."""
        return ["vertex", TRACED_USAGE] if self.shadows.served else ["vertex"]

    def follow(
        self, gpu: Any, textures: Any, vertices: Any, copies: Any,
        casting: bool, shadows_traced: bool, bouncing: bool, reflecting: bool, sheltering: bool = False, soaking: bool = False,
    ) -> "set[str]":
        """Have this frame's rays meet what `textures` draws, from the geometry buffer `vertices`,
        and its `copies`, for the lights' shadows while they are `casting` them and
        the surfaces read the `shadows_traced`, for the bounced light
        while the picture is `bouncing` it and for the reflections while it is `reflecting`, for what keeps the rain off while it is
        `sheltering`, and for the light from behind while some is `soaking` into a surface; the parts of the frame tracing the
        shadows and the light from behind draws, where there are any to trace. A GPU without room for the
        scene leaves the lights the shadows of the atlas, and the bounced light and the reflections to
        what the picture shows, warning once."""
        self.bounce.follow(None)
        self.reflections.follow(None)
        self.soaked.follow(None)
        self._surfaces.lights_cast = casting
        self.finds_every_shadow = False
        if self._bent is None:
            return set()
        casting = casting and shadows_traced and self.shadows.has_lights_to_trace(textures)
        every_mesh = self._scene.casters_of(textures).are_every_mesh
        bouncing = bouncing and self.bounce.served and every_mesh
        reflecting = reflecting and self.reflections.served and every_mesh
        soaking = soaking and self.soaked.served and every_mesh
        if not casting and not bouncing and not reflecting and not sheltering and not soaking:
            self._hold_nothing()
            return set()
        try:
            moved = self._scene.follow(gpu, textures, vertices, copies)
            moved |= self._bent.follow(gpu, textures, self._scene.casters_of(textures), self._scene.structure)
            known = (bouncing or reflecting or soaking) and self._surfaces.follow(gpu, textures, self._scene, self._bent.corners(gpu))
            if known:
                self.bounce.follow(self._surfaces if bouncing else None)
                self.reflections.follow(self._surfaces if reflecting else None)
                self.soaked.follow(self._surfaces if soaking else None)
        except RuntimeError as refusal:
            self._hold_nothing()
            if not self._warned:
                self._warned = True
                log.warning(f"Scene Render traces no shadows, bounced light or reflections: {refusal}")
            return set()
        parts = {TracedSoakedLight.PART} if known and soaking else set()
        if not casting or self._scene.structure is None:
            return parts
        self.shadows.follow(moved)
        self.finds_every_shadow = self._scene.holds_every_caster
        return parts | {TracedShadows.PART}

    def follow_as(self, other: "TracedLight") -> None:
        """Have this frame's rays meet what those of `other`, another camera's, do."""
        self.finds_every_shadow = other.finds_every_shadow
        self.shadows.follow_as(other.shadows)
        self.bounce.follow(other.bounce.surfaces)
        self.reflections.follow(other.reflections.surfaces)
        self.soaked.follow(other.soaked.surfaces)

    @property
    def structure(self) -> Any:
        """The scene this frame's rays are traced through; `None` where there is none."""
        return self._scene.structure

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

    def drawn(self, shadows: bool, bounced_light: bool, light_from_behind: bool) -> None:
        """The camera's frame was drawn, with its traced `shadows`, its `bounced_light` and its
        `light_from_behind` or without, and is the one before its next."""
        self.shadows.drawn(shadows)
        self.bounce.drawn(bounced_light)
        self.soaked.drawn(light_from_behind)

    def scene_drawn(self) -> None:
        """Every camera's frame was drawn: the scene their rays met is the one before the next."""
        if self._bent is not None:
            self._bent.drawn()
