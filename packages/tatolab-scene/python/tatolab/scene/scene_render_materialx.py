# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The materials a Scene Render draws through the shader MaterialX's own generator writes.

The color pass shades every surface first. For each material whose surface reads a MaterialX
document, the generator writes the pixel shader off the frame, the engine builds its kernel off
the frame, and once it is ready a pass after the color pass draws that material's meshes again
through it, at the depth the color pass left, over the color the color pass wrote. Until
then, and for good where generating or building it fails, the material keeps the color pass's
shading, and the failure is named once in the log. The light is the scene's, as the color pass
reads it: the dome light's from the same prefiltered cubes, and every other light's from the same
records, in the same shadows.
"""

from __future__ import annotations

import time
from collections.abc import Mapping
from concurrent.futures import Future, ThreadPoolExecutor
from dataclasses import replace
from pathlib import Path
from typing import Any

from tatolab.sdk import log

from . import _native
from .materialx_shaders import (
    ENVIRONMENT_TEXTURES,
    PIXEL_UNIFORM_BUFFER,
    GeneratedMaterialShader,
    MaterialXShaderNotGenerated,
    SceneRenderBindings,
    scene_render_fragment,
)
from .materialx_inputs import members_given
from .materialx_relief import generated_material_shader
from .preview_surface_materialx import where_the_eye_lies
from .scene_render_area_lights import AREA_LIGHT_FACES_SLANG
from .scene_render_dome_suns import SUNS_SPECULAR_BINDING
from .scene_render_environment import IRRADIANCE_BINDING, SPECULAR_BINDING, SPECULAR_LEVELS, TRILINEAR
from .scene_render_frame_passes import DEPTH_ATTACHMENT, HDR_BRIGHTEST, HDR_COLOR, HDR_COLOR_FORMAT, FramePass
from .scene_render_frame_program import BytesSeenFromTheEye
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
    SCENE_RENDER_SHARED_SLANG,
)
from .scene_render_own_shadows import OwnShadowsOfMaterials
from .scene_render_preview_surfaces import ColorLaidOver, PreviewSurfaces
from .scene_render_shadows import SHADOW_ATLAS_BINDING, SHADOW_ATLAS_SAMPLER

#: Where the color pass binds what a MaterialX pixel shader reads, its own values after every
#: binding the vertex stage takes.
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


#: The draw arguments a MaterialX pass leaves out: it draws its meshes' corners in their own order.
_INDEXED = ("index_buffer", "index_type", "index_count")


def image_of_each_texture(
    shader: GeneratedMaterialShader, images: "list[tuple[str, int]]", pictures: "Mapping[str, int]" = {}
) -> "dict[str, int]":
    """The index of the image each texture `shader` reads is read from: the drawing's, matched by
    the file the document names, as the drawing names it too, or the live picture's `pictures`
    holds for the input naming the file. Raises `MaterialXShaderNotGenerated` for one with
    neither."""
    by_file = dict(images)
    live = {
        member: image
        for name, image in pictures.items()
        for member in shader.members_by_input.get(name.replace(":", "/"), ())
        if member in shader.textures
    }
    index_of: "dict[str, int]" = {}
    for name, file in shader.textures.items():
        if name in ENVIRONMENT_TEXTURES:
            continue
        index = live.get(name, by_file.get(file))
        if index is None:
            raise MaterialXShaderNotGenerated(f"the drawing holds no image for the texture `{name}`")
        index_of[name] = index
    return index_of


def image_values(shader: GeneratedMaterialShader) -> "dict[str, str]":
    """The value of `shader`'s own holding the index of each of its textures' images, as
    `scene_render_fragment` takes it."""
    return {name: f"{name}_image" for name in shader.textures if name not in ENVIRONMENT_TEXTURES}


class MaterialXMaterials:
    """Each MaterialX material a Scene Render has met: its shader generated once, its kernel
    asked for once, and the passes that draw it once that kernel is ready."""

    def __init__(self, kernel_arguments: "dict[str, Any]") -> None:
        self._kernel_arguments = {
            **kernel_arguments,
            "depth_test": "less_or_equal",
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
        self._generating = ThreadPoolExecutor(max_workers=1, thread_name_prefix="materialx")
        # By (document, material): the shader being generated, then the kernel asked for.
        self._generated: "dict[tuple[str, str | None], Future[tuple[GeneratedMaterialShader, float]]]" = {}
        # By the material's index and path: the kernel asked for, which drops every other material.
        self._requests: "dict[tuple[int, str], Any]" = {}
        self._asked_at: "dict[tuple[int, str], float]" = {}
        self._warned: "set[str]" = set()
        #: The image each material input a live picture feeds reads this frame, by the material's
        #: path and the input's name.
        self.pictures: "dict[tuple[str, str], int]" = {}
        #: The project's own shadows in each surface's shader, while it names some.
        self.own_shadows = OwnShadowsOfMaterials(self._warn_once)
        self.preview_surfaces = PreviewSurfaces(
            self._kernel_arguments,
            BINDINGS,
            self._generating,
            self._warn_once,
            _native.DrawingTextures.MOST_IMAGES,
            self.own_shadows,
        )

    def _warn_once(self, words: str) -> None:
        if words not in self._warned:
            self._warned.add(words)
            log.warning(words)

    def preview_surfaces_ready(self, gpu: Any, textures: Any, view: Any, most_turns: int) -> bool:
        """Whether this frame's MaterialX passes draw every Preview Surface of `textures`, which
        the color pass then leaves to them, asking for the generation and kernels of each shape
        met for the first time. `most_turns` is how often the color pass may be drawn to lay what
        it draws between their see-through ones."""
        self._warn_of_pictures_no_material_reads(textures)
        return self.preview_surfaces.take_up(gpu, textures, view, most_turns, self.pictures)

    def _warn_of_pictures_no_material_reads(self, textures: Any) -> None:
        if not self.pictures:
            return
        held = {path for _, path, *_ in textures.materialx_materials}
        held.update(row["path"] for row in getattr(textures, "preview_surface_materials", []))
        for path in {path for path, _ in self.pictures} - held:
            self._warn_once(
                f"Scene Render's `material_pictures` names {path!r}, which no object it draws is drawn with"
            )

    def _pictures_of(self, path: str, shader: GeneratedMaterialShader) -> "dict[str, int]":
        """The live pictures feeding the material at `path`, by the input of its document."""
        pictures = {name: image for (material, name), image in self.pictures.items() if material == path}
        for name in pictures:
            members = shader.members_by_input.get(name.replace(":", "/"), ())
            if not any(member in shader.textures for member in members):
                self._warn_once(f"Scene Render feeds no picture into {name!r} of {path}: its document has no such image")
        return pictures


    def passes(
        self,
        gpu: Any,
        textures: Any,
        draw_arguments: "dict[str, Any]",
        targets: Any,
        extent: "tuple[int, int]",
        constants: Any,
        lit_by: "dict[str, Any]",
        view: Any,
        color_laid_over: ColorLaidOver,
    ) -> "tuple[list[FramePass], list[FramePass]]":
        """The passes drawing each MaterialX material of `textures` whose kernel is ready, over
        `targets`' color and at its depth, asking for the generation and kernel of each one met
        for the first time, and every Preview Surface when `preview_surfaces_ready` found them
        ready this frame, seen through `view`, as `DrawingTextures.view` hands it back: those
        drawing opaque surfaces, which the color pass's first part draws before, then those laying
        see-through ones over what is behind them, with what the color pass's second part lays
        over it, which `color_laid_over` draws, between them, farthest first."""
        eye = view[1]
        opaque, see_through = self.preview_surfaces.passes(draw_arguments, targets, extent, constants, lit_by, eye, gpu, color_laid_over)
        materials = textures.materialx_materials
        if not materials:
            return opaque, see_through
        if textures.environment_radiance is None:
            self._warn_once(
                "Scene Render draws its MaterialX materials in its own shading: they are lit by a "
                "dome light's image, and the scene has none"
            )
            return opaque, see_through
        drawn: "list[FramePass]" = []
        for index, path, document, material, images, corners, given in materials:
            kernel = self._ready_kernel(gpu, index, path, document, material)
            if kernel is None:
                continue
            shader = self._generated[(document, material)].result()[0]
            try:
                read_from = image_of_each_texture(shader, images, self._pictures_of(path, shader))
            except MaterialXShaderNotGenerated as failure:
                self._warn_once(f"Scene Render draws the MaterialX material {path} in its own shading: {failure}")
                continue
            # The dome's color and intensity reach the environment reads themselves.
            values = shader.uniforms.packed(
                {
                    **members_given(shader, given),
                    **{f"{name}_image": image for name, image in read_from.items()},
                    "u_viewPosition": eye,
                    "u_envLightIntensity": 1.0,
                    "u_envRadianceMips": SPECULAR_LEVELS,
                }
            )
            bindings = {
                name: binding
                for name, binding in {**draw_arguments["bindings"], **lit_by}.items()
                if name in kernel.binding_names
            }
            bindings[PIXEL_UNIFORM_BUFFER] = BytesSeenFromTheEye(values, where_the_eye_lies(shader))
            arguments = {name: value for name, value in draw_arguments.items() if name not in _INDEXED}
            # One draw over the span of its meshes' corners, since a kernel is drawn once a
            # batch; its shader drops the corners of every mesh between them bound elsewhere.
            first = min(start for start, _ in corners)
            end = max(start + count for start, count in corners)
            drawn.append(
                FramePass(
                    "materialx",
                    kernel,
                    {
                        **arguments,
                        "bindings": bindings,
                        "color_targets": [targets[HDR_COLOR]],
                        "extent": extent,
                        "push_constants": constants,
                        "depth_target": targets[DEPTH_ATTACHMENT],
                        "keep": [targets[HDR_COLOR], targets[DEPTH_ATTACHMENT]],
                        "first_vertex": first,
                        "vertex_count": end - first,
                    },
                )
            )
        return drawn + opaque, see_through

    def _ready_kernel(
        self, gpu: Any, index: int, path: str, document: str, material: "str | None"
    ) -> Any:
        """The kernel `path`'s material draws through, once it is ready; `None` meanwhile, and for
        good once generating or building it failed."""
        key = (document, material)
        if key not in self._generated:
            self._generated[key] = self._generating.submit(self._generate, document, material)
            return None
        generating = self._generated[key]
        if not generating.done():
            return None
        if generating.exception() is not None:
            self._warn_once(
                f"Scene Render draws the MaterialX material {path} in its own shading: {generating.exception()}"
            )
            return None
        shader, generated_in_ms = generating.result()
        drawn_as = (index, path)
        request = self._requests.get(drawn_as)
        if request is None:
            try:
                fragment = scene_render_fragment(
                    shader, image_values(shader), SCENE_RENDER_SHARED_SLANG, BINDINGS, index
                )
            except Exception as failure:
                self._warn_once(f"Scene Render draws the MaterialX material {path} in its own shading: {failure}")
                self._generated[key] = _failed(failure)
                return None
            self._asked_at[drawn_as] = time.perf_counter()
            request = gpu.request_graphics_kernel(
                color_attachment_formats=[HDR_COLOR_FORMAT],
                fragment_source=fragment,
                label=f"materialx {path}",
                **self._kernel_arguments,
            )
            self._requests[drawn_as] = request
            log.info(f"Scene Render generated the MaterialX shader of {path} in {generated_in_ms:.0f} ms")
            return None
        if request.state == "refused":
            self._warn_once(f"Scene Render draws the MaterialX material {path} in its own shading: {request.refusal}")
            return None
        if request.state != "ready":
            return None
        if drawn_as in self._asked_at:
            log.info(
                f"Scene Render draws {path} through its MaterialX shader, its kernel ready "
                f"{(time.perf_counter() - self._asked_at.pop(drawn_as)) * 1000.0:.0f} ms after it was asked for"
            )
        return self.own_shadows.kernel(
            gpu,
            drawn_as,
            request.kernel(),
            lambda shadow_read: scene_render_fragment(
                shader,
                image_values(shader),
                SCENE_RENDER_SHARED_SLANG,
                replace(BINDINGS, shadow_read=shadow_read),
                index,
            ),
            {
                "color_attachment_formats": [HDR_COLOR_FORMAT],
                "label": f"materialx {path} with the project's shadows",
                **self._kernel_arguments,
            },
        )

    @staticmethod
    def _generate(document: str, material: "str | None") -> "tuple[GeneratedMaterialShader, float]":
        started = time.perf_counter()
        shader = generated_material_shader(Path(document), material)
        return shader, (time.perf_counter() - started) * 1000.0


def _failed(failure: BaseException) -> "Future[tuple[GeneratedMaterialShader, float]]":
    failed: "Future[tuple[GeneratedMaterialShader, float]]" = Future()
    failed.set_exception(failure)
    return failed
