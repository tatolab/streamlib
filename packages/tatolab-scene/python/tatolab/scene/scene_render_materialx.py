# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The surfaces of a Scene Render, each drawn through the shader MaterialX's own generator writes.

The color pass draws the camera cards, and every opaque surface black at its depth; a pass after it
draws each surface through its own shader, over that black at that depth (`scene_render_surfaces`).
The light is the scene's: the dome lights' from prefiltered cubes, and every other light's from the
drawing's records, in its shadows, with the ambient occlusion, the reflections and the bounced light
the passes ahead of it found.
"""

from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
from typing import Any, Mapping

from tatolab.sdk import log

from . import _native
from .materialx_shaders import SceneRenderBindings
from .scene_render_area_lights import AREA_LIGHT_FACES_SLANG
from .scene_render_cut_outs import CutOuts
from .scene_render_dome_suns import SUNS_SPECULAR_BINDING
from .scene_render_far_sides import FarSidesOfTheGlass
from .scene_render_environment import IRRADIANCE_BINDING, SPECULAR_BINDING, SPECULAR_LEVELS, TRILINEAR
from .scene_render_frame_passes import HDR_BRIGHTEST
from .scene_render_images import CLAMPED_IMAGES_BINDING, IMAGES_BINDING
from .scene_render_color_pass_bindings import (
    AREA_LIGHT_TABLE_BINDING_NUMBER,
    CLAMPED_IMAGES_BINDING_NUMBER,
    ENVIRONMENT_FIRST_BINDING,
)
from .scene_render_shaders import (
    SCENE_RENDER_DOME_SUNS_READ_SLANG,
    SCENE_RENDER_REFLECTIONS_READ_SLANG,
    SCENE_RENDER_SHADOW_READ_SLANG,
)
from .scene_render_in_view import MeshesShown
from .scene_render_instances import DRAWS_OF_ONE_KERNEL_IN_A_BATCH, CopiesOfAnObject
from .scene_render_matte import MatteKernels
from .scene_render_own_shadows import OwnShadowsOfMaterials
from .scene_render_shadows import SHADOW_ATLAS_BINDING, SHADOW_ATLAS_SAMPLER
from .scene_render_surfaces import Surfaces, SurfacesSeen

#: Where the passes drawing the surfaces bind what a surface's shader reads, its own values after
#: every binding the vertex stage takes.
BINDINGS = SceneRenderBindings(
    images=IMAGES_BINDING,
    specular=SPECULAR_BINDING,
    specular_binding=ENVIRONMENT_FIRST_BINDING,
    specular_levels=SPECULAR_LEVELS,
    irradiance=IRRADIANCE_BINDING,
    irradiance_binding=ENVIRONMENT_FIRST_BINDING + 1,
    shadow_read=SCENE_RENDER_SHADOW_READ_SLANG,
    dome_suns_read=SCENE_RENDER_DOME_SUNS_READ_SLANG,
    area_lights_read=AREA_LIGHT_FACES_SLANG.replace("THE_AREA_LIGHT_TABLE_NUMBER", str(AREA_LIGHT_TABLE_BINDING_NUMBER)),
    reflections_read=SCENE_RENDER_REFLECTIONS_READ_SLANG,
    uniforms_binding=CLAMPED_IMAGES_BINDING_NUMBER + 1,
    brightest=HDR_BRIGHTEST,
)


class MaterialXMaterials:
    """The surfaces of the scene a Scene Render draws, the matte kernels drawing those whose own
    shader is not ready, and the draws of them in each view."""

    def __init__(self, gpu: Any, project_directory: str, kernel_arguments: "dict[str, Any]") -> None:
        kernel_arguments = {
            **kernel_arguments,
            "depth_test": "greater_or_equal",
            "depth_write": False,
            # Only what the stages read: a sampler for a binding neither declares is refused.
            "samplers": {
                IMAGES_BINDING: kernel_arguments["samplers"][IMAGES_BINDING],
                CLAMPED_IMAGES_BINDING: kernel_arguments["samplers"][CLAMPED_IMAGES_BINDING],
                SPECULAR_BINDING: TRILINEAR,
                SUNS_SPECULAR_BINDING: TRILINEAR,
                SHADOW_ATLAS_BINDING: SHADOW_ATLAS_SAMPLER,
            },
        }
        self.matte = MatteKernels(gpu, project_directory, kernel_arguments, BINDINGS)
        self._warned: "set[str]" = set()
        #: The image each material input a live picture feeds reads this frame, by the material's
        #: path and the input's name.
        self.pictures: "dict[tuple[str, str], int]" = {}
        #: The project's own shadows in each surface's shader, while it names some.
        self.own_shadows = OwnShadowsOfMaterials(self._warn_once)
        self.surfaces = Surfaces(
            kernel_arguments,
            BINDINGS,
            ThreadPoolExecutor(max_workers=1, thread_name_prefix="materialx"),
            self._warn_once,
            _native.DrawingTextures.MOST_IMAGES,
            self.own_shadows,
            self.matte,
            CutOuts(gpu, kernel_arguments),
            FarSidesOfTheGlass(kernel_arguments, BINDINGS),
        )
        #: The surfaces as the stage's camera sees them, and as the editor view does.
        self.in_the_picture = SurfacesSeen(self.surfaces)
        self.in_the_editor_view = SurfacesSeen(self.surfaces, shows_far_sides=False, as_they_are=True)
        #: Where the meshes of the drawing drawn stand, which each view draws those it sees of.
        self.meshes = MeshesShown()
        self._cameras_reading_what_is_mirrored: "set[str]" = set()
        # The path and the index of each material of the drawing they were last read from.
        self._numbered: "list[tuple[str, int]]" = []
        self._numbered_of: Any = None

    def _warn_once(self, words: str) -> None:
        if words not in self._warned:
            self._warned.add(words)
            log.warning(words)

    def plan(
        self, gpu: Any, seen: SurfacesSeen, textures: Any, view: Any, copies: "Mapping[int, CopiesOfAnObject]"
    ) -> None:
        """Plan the draws of every surface of `textures` in `seen`, seen through `view`, as
        `DrawingTextures.view` hands it back, with the instanced objects' `copies`, asking for the
        shader and kernel of each kind met for the first time."""
        self._warn_of_pictures_no_material_reads(textures)
        if self.own_shadows.followed and self.surfaces.values_built_in.left_out != "nothing":
            self._warn_once("Scene Render leaves no part of its surfaces' shaders out while `shadow_shader` names the project's own")
        self.surfaces.take_up(gpu, textures, self.pictures)
        # The color pass draws the scene and each object's copies, and then in each turn the cards of it.
        turns = max(DRAWS_OF_ONE_KERNEL_IN_A_BATCH - 1 - len(copies), 1)
        self.meshes.take_up(textures)
        seen.plan(gpu, self.surfaces.see_through, view, copies, turns, self.meshes)

    @property
    def light_soaks_in(self) -> bool:
        """Whether light soaks into any surface of the drawing as the last frame planned drew it."""
        return any(map(self.surfaces.soaks, set(self.surfaces.kinds.values())))

    def seen_by_another_camera(self) -> SurfacesSeen:
        """The same surfaces as one more of the scene's cameras sees them."""
        return SurfacesSeen(self.surfaces)

    def mirrored_share_read_by(self, camera: str, read: bool) -> None:
        """Whether the frames of `camera` read how much of its light each surface mirrors, or no longer
        do: the surfaces, which every camera draws through, tell it while any of them does."""
        (self._cameras_reading_what_is_mirrored.add if read else self._cameras_reading_what_is_mirrored.discard)(camera)
        self.surfaces.tell_what_they_mirror = bool(self._cameras_reading_what_is_mirrored)

    def placed_again(self, before: Any, now: Any) -> None:
        """`now`, drawn from now on, is the drawing `before` with some of its meshes, lights or cameras
        moved: its materials are the same."""
        self.surfaces.placed_again(before, now)
        if self._numbered_of is before:
            self._numbered_of = now

    def numbers_of(self, textures: Any, paths: "set[str]") -> "list[int]":
        """The index in the drawing of `textures` of each material at one of `paths`."""
        if not paths:
            return []
        return [index for path, index in self._numbers(textures) if path in paths]

    def _numbers(self, textures: Any) -> "list[tuple[str, int]]":
        """The path and the index of each material of `textures`, read from it once."""
        if self._numbered_of is not textures:
            rows = [*textures.materialx_materials, *textures.preview_surface_materials]
            self._numbered, self._numbered_of = [(row["path"], row["index"]) for row in rows], textures
        return self._numbered

    def _warn_of_pictures_no_material_reads(self, textures: Any) -> None:
        if not self.pictures:
            return
        held = {path for path, _ in self._numbers(textures)}
        for path in {path for path, _ in self.pictures} - held:
            self._warn_once(
                f"Scene Render's `material_pictures` names {path!r}, which no object it draws is drawn with"
            )
