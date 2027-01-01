# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a Scene Render needs of each surface it draws, whichever MaterialX material it is: the shader
MaterialX writes for it, its Slang as a fragment stage, and the values the shader draws it with.

A surface is a row of `DrawingTextures.preview_surface_materials`, a USD Preview Surface or a glTF
file's material, or one of `DrawingTextures.materialx_materials`, whose shader is that of the
MaterialX document it names. Surfaces of one kind share a shader: Preview Surfaces whose textures
feed the same inputs the same way, and the materials of one document. Documents that differ in
nothing but their values and the files they name are written the same shader, so `DocumentsAlike`
draws them all as the first of them."""

from __future__ import annotations

import time
from collections.abc import Mapping
from pathlib import Path
from typing import Any, Callable, NamedTuple

from .materialx_inputs import members_given
from .materialx_relief import generated_material_shader
from .materialx_shaders import (
    ENVIRONMENT_TEXTURES,
    GeneratedMaterialShader,
    MaterialXShaderNotGenerated,
    SceneRenderBindings,
    scene_render_fragment,
    telling_what_it_mirrors,
)
from .materialx_soaked_light import are_given_to_soak
from .preview_surface_materialx import (
    DOME_REFLECTION_OCCLUSION,
    DOME_SCATTER_OCCLUSION,
    OCCLUSION_DECLARATIONS,
    OCCLUSION_ENTRY_LINES,
    SLOT_ENTRY_LINE,
    SurfaceShape,
    generated_preview_surface_shader,
    image_of_each_texture,
    is_textured,
    shape_of,
    values_of,
    with_a_slot_for_each_surface,
)
from .preview_surfaces_read_alike import read_as, shapes_read_alike
from .scene_render_color_pass_outputs import beside_its_mirrored_share, laid_over_the_video
from .scene_render_environment import SPECULAR_LEVELS
from .scene_render_frame_passes import HDR_COLOR, SHOWN_AS_IT_ARRIVES, VIDEO_LIGHT
from .scene_render_glass import GLASS_SLANG, showing_what_is_behind_it
from .scene_render_shaders import SCENE_RENDER_OCCLUSION_READ_SLANG, SCENE_RENDER_SHARED_SLANG
from .scene_render_soaked_light import with_the_soaked_light_drawn_apart
from .scene_render_traced_shadows_read import reading_no_traced_shadows


#: What colors the light a document's material draws, Slang of the fragment.
TINT_OF_A_DOCUMENT = "fragment.tint"


class MaterialXDocument(NamedTuple):
    """The document a material draws through, and the material of it, or `None` for its first, and
    whether the stage has light soak into it, whatever its document says."""

    document: str
    material: "str | None"
    given_to_soak: bool = False


class Matte(NamedTuple):
    """How a surface is drawn while its own shader is not ready, or cannot be: `scene_render_matte`."""


class SurfaceKind(NamedTuple):
    """What the kernel drawing a surface depends on: what its shader is written from, whether it
    is laid over what is behind it, and whether an opaque one writes how much of its light it mirrors."""

    shader: "SurfaceShape | MaterialXDocument | Matte"
    see_through: bool
    tells_what_it_mirrors: bool = False

    @property
    def draws_glass(self) -> bool:
        """Whether its shader shows what is behind it bent through it."""
        return self.see_through and isinstance(self.shader, SurfaceShape) and self.shader.glass

    def telling(self, what_it_mirrors: bool) -> "SurfaceKind":
        """The kind drawing the same, which writes how much of its light it mirrors or does not; one laid
        over what is behind it never does."""
        return self._replace(tells_what_it_mirrors=what_it_mirrors and not self.see_through)

    @property
    def labeled(self) -> str:
        """The surfaces of the kind in words that tell its kernels from those of every other."""
        return f"{self.named}{' see-through' if self.see_through else ''}{' telling what they mirror' if self.tells_what_it_mirrors else ''}"

    @property
    def drawn_instead(self) -> str:
        """How its surfaces are drawn where its shader cannot be had."""
        return "without telling what they mirror" if self.tells_what_it_mirrors else "matte"

    @property
    def named(self) -> str:
        """The surfaces of the kind in words."""
        if isinstance(self.shader, MaterialXDocument):
            of = f"{self.shader.material} of " if self.shader.material else ""
            return f"the MaterialX material {of}{Path(self.shader.document).name}"
        if isinstance(self.shader, Matte):
            return "the matte surfaces"
        shape = self.shader
        read = ", ".join(texture.name for texture in shape.textures)
        return f"the {shape.model} surfaces reading {f'{read} from textures' if read else 'no texture'}"


#: What a see-through surface is drawn into: it hides a card's video behind it as it does the light.
LAID_OVER_TARGETS = (HDR_COLOR, SHOWN_AS_IT_ARRIVES, VIDEO_LIGHT)


def targets_of(kind: SurfaceKind) -> "tuple[str, ...]":
    """The targets the surfaces of `kind` are drawn into: the light alone, but for what they tell beside."""
    return LAID_OVER_TARGETS if kind.see_through else LAID_OVER_TARGETS[: 2 if kind.tells_what_it_mirrors else 1]


def shader_of(row: "dict[str, Any]") -> "SurfaceShape | MaterialXDocument":
    """What the shader of the surface `row` is written from."""
    if "document" not in row:
        return shape_of(row)
    return MaterialXDocument(row["document"], row["material"], are_given_to_soak(row["given"]))


def kinds_of(rows: "list[dict[str, Any]]") -> "dict[int, list[SurfaceKind]]":
    """The kinds of shader each surface of `rows` draws through, by its row: one for its opaque
    meshes, one for its see-through ones, which shares its shader with as many others as it can."""
    drawn = {id(row): _drawn_opaque_and_see_through(row) for row in rows}
    laid_over = [row for row in rows if drawn[id(row)][1]]
    alike = shapes_read_alike(shape_of(row) for row in laid_over if "document" not in row)
    kinds = {}
    for row in rows:
        shader = shader_of(row)
        laid_over_by = alike.get(shader, shader) if isinstance(shader, SurfaceShape) else shader
        kinds[id(row)] = [
            SurfaceKind(laid_over_by if see_through else shader, see_through)
            for see_through, is_drawn in zip((False, True), drawn[id(row)])
            if is_drawn
        ]
    return kinds


def _drawn_opaque_and_see_through(row: "dict[str, Any]") -> "tuple[bool, bool]":
    """Whether the surface `row` has opaque meshes, and see-through ones, instanced ones among them."""
    copied = {shows_through for _object, _first, _count, shows_through in row["copied"]}
    return bool(row["opaque"]) or False in copied, bool(row["see_through"]) or True in copied


class DocumentsAlike:
    """The kind each MaterialX document's surfaces are drawn as: that of the first document MaterialX
    wrote the same shader for. A value that changes what is written keeps its document apart."""

    def __init__(self) -> None:
        self._first: "dict[tuple[str, str, bool, bool], SurfaceKind]" = {}
        self._drawn_as: "dict[SurfaceKind, SurfaceKind]" = {}

    def drawn_as(self, kind: SurfaceKind) -> SurfaceKind:
        """The kind `kind` is drawn as: itself until its shader is `written`."""
        return self._drawn_as.get(kind, kind)

    def written(self, kind: SurfaceKind, shader: GeneratedMaterialShader) -> SurfaceKind:
        """The kind `kind`, whose shader `shader` is, is drawn as from now on."""
        if kind not in self._drawn_as and isinstance(kind.shader, MaterialXDocument):
            written = (shader.pixel_source, shader.vertex_data_struct, *kind[1:])
            self._drawn_as[kind] = self._first.setdefault(written, kind)
        return self.drawn_as(kind)


def generated_shader(kind: SurfaceKind) -> GeneratedMaterialShader:
    """The pixel shader MaterialX writes for the surfaces of `kind`."""
    if isinstance(kind.shader, MaterialXDocument):
        return with_a_slot_for_each_surface(
            generated_material_shader(
                Path(kind.shader.document), kind.shader.material, kind.see_through, kind.shader.given_to_soak
            )
        )
    assert isinstance(kind.shader, SurfaceShape)
    return generated_preview_surface_shader(
        kind.shader.textures, kind.see_through, kind.shader.model, kind.shader.slots
    )


def generated_in_ms(kind: SurfaceKind) -> "tuple[GeneratedMaterialShader, float]":
    """The `generated_shader` of `kind`, and how many milliseconds writing it took."""
    started = time.perf_counter()
    shader = generated_shader(kind)
    return shader, (time.perf_counter() - started) * 1000.0


def surface_fragment(kind: SurfaceKind, shader: GeneratedMaterialShader, bindings: SceneRenderBindings) -> str:
    """The Scene Render fragment stage of `shader`, that of `kind`, bound as `bindings` says."""
    fragment = light_fragment(kind, shader, bindings)
    if kind.see_through:
        return laid_over_the_video(reading_no_traced_shadows(fragment))
    if shader.soaks:
        return with_the_soaked_light_drawn_apart(fragment, kind.tells_what_it_mirrors)
    return beside_its_mirrored_share(fragment) if kind.tells_what_it_mirrors else fragment


def light_fragment(kind: SurfaceKind, shader: GeneratedMaterialShader, bindings: SceneRenderBindings) -> str:
    """The fragment stage of `surface_fragment` that returns the light alone, leaving how much of it is mirrored
    in `mirrored_share` where its `kind` tells, and the light that soaks into it in what `materialx_soaked_light` names."""
    if isinstance(kind.shader, MaterialXDocument):
        fragment = scene_render_fragment(
            shader,
            image_of_each_texture(shader),
            SCENE_RENDER_SHARED_SLANG,
            bindings,
            entry_lines=SLOT_ENTRY_LINE,
            tint=TINT_OF_A_DOCUMENT,
        )
    else:
        fragment = preview_surface_fragment(shader, bindings, kind.draws_glass)
    return telling_what_it_mirrors(fragment) if kind.tells_what_it_mirrors and not shader.soaks else fragment


def preview_surface_fragment(
    shader: GeneratedMaterialShader, bindings: SceneRenderBindings, glass: bool = False
) -> str:
    """The Scene Render fragment stage of a Preview Surface's `shader`, bound as `bindings` says,
    reading the ambient occlusion and each texture by the material of the fragment drawn, and
    showing what is behind it bent and tinted where it is `glass`."""
    fragment = scene_render_fragment(
        shader,
        image_of_each_texture(shader),
        SCENE_RENDER_SHARED_SLANG,
        bindings,
        SCENE_RENDER_OCCLUSION_READ_SLANG + OCCLUSION_DECLARATIONS + (GLASS_SLANG if glass else ""),
        OCCLUSION_ENTRY_LINES,
        DOME_REFLECTION_OCCLUSION,
        DOME_SCATTER_OCCLUSION,
        second_coordinates="fragment.second_texture_coordinates",
    )
    return showing_what_is_behind_it(fragment) if glass else fragment


def values_of_a_surface(
    kind: SurfaceKind, shader: GeneratedMaterialShader, row: "dict[str, Any]", images_read: "Mapping[str, int]"
) -> bytes:
    """One set of the values of `shader`, that of `kind`, or for a document its own: those of the
    surface `row`, a document's textures read from the images `images_read` holds. The eye's position
    is left for each frame to write."""
    if isinstance(kind.shader, SurfaceShape):
        own = values_of(shader, read_as(kind.shader.textures, row))
    else:
        own = {**own_values_of_a_document(shader, row), **{f"{name}_image": image for name, image in images_read.items()}}
    # The dome's color and intensity reach the environment reads themselves.
    return shader.uniforms.packed({**own, "u_envLightIntensity": 1.0, "u_envRadianceMips": SPECULAR_LEVELS})


def own_values_of_a_document(shader: GeneratedMaterialShader, row: "dict[str, Any]") -> "dict[str, object]":
    """Every value of the surface `row`, by the member of `shader`, its document's, holding it: those
    it is given over those its document says."""
    return {**{member.name: member.value for member in shader.uniforms.members}, **members_given(shader, row["given"])}


def document_images(
    shader: GeneratedMaterialShader, images: "list[tuple[str, int]]", pictures: "Mapping[str, int]", most_images: int
) -> "dict[str, int]":
    """The index of the image each texture `shader`, a document's, reads is read from: the
    drawing's, matched by the file the document names, as the drawing names it too, or the live
    picture's `pictures` holds for the input naming the file. Raises `MaterialXShaderNotGenerated`
    for one with neither, or past the `most_images` the shaders read."""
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
        if index >= most_images:
            raise MaterialXShaderNotGenerated(f"it reads an image past the first {most_images}")
        index_of[name] = index
    return index_of


def within_the_images(row: "dict[str, Any]", most_images: int, warn: "Callable[[str], None]") -> "dict[str, Any]":
    """`row`, a Preview Surface, each input reading an image past the `most_images` the shaders read
    drawn as if the image were white, its heights left out, which `warn` is told."""
    past = {name for name, value in row["inputs"].items() if is_textured(value) and value["image"] >= most_images}
    if not past:
        return row
    warn(f"Scene Render draws {', '.join(sorted(past))} of {row['path']} without its image, past the first {most_images}")
    inputs = {}
    for name, value in row["inputs"].items():
        if name not in past:
            inputs[name] = value
        elif name != "displacement":
            white = [scale + bias for scale, bias in zip(value["scale"], value["bias"])]
            channel = value["channel"]
            inputs[name] = white[:3] if channel == "rgb" else [white["rgba".index(channel)]] * 3
    return {**row, "inputs": inputs}
