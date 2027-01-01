# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Every Preview Surface a Scene Render opens is translated to MaterialX's own `UsdPreviewSurface`
and drawn through the shader MaterialX writes for it, its specular workflow, clearcoat, index of
refraction, opacity and emission among its values, and is drawn matte until its kernel is ready.
A value edited or driven on the stage reaches the shader's
values without another shader."""

from __future__ import annotations

import struct
from collections import Counter
from operator import is_
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

import tatolab.scene.scene_render_materialx as materialx_module
from materialx_stand_ins import (
    NO_LIGHTS,
    NO_VERTEX_SHARED,
    SHOWN_ANYWHERE,
    DRAW_ARGUMENTS,
    StandInGpu,
    StandInKernel,
    a_scene_render_s_materials,
    copies_what_is_behind,
    corners_drawn,
    drawn_by,
    is_matte,
    passes_until,
    ready_passes,
    values_of_the_draw,
    view_from,
)
from tatolab.scene import _native, scene_render_surfaces
from tatolab.scene.preview_surface_materialx import (
    MOST_SURFACES_A_DRAW,
    SurfaceShape,
    TextureFed,
    generated_preview_surface_shader,
    shape_of,
    values_of,
)
from tatolab.scene.scene_render_color_pass_outputs import COLOR_PASS_OUTPUT_FORMATS
from tatolab.scene.scene_render_frame_passes import HDR_COLOR_FORMAT
from tatolab.scene.scene_render_glass import FAR_SIDES_BINDING, FAR_SIDES_NEARNESS_BINDING
from tatolab.scene.scene_render_instances import DRAWS_OF_ONE_KERNEL_IN_A_BATCH
from tatolab.scene.scene_render_materialx import BINDINGS, MaterialXMaterials
from tatolab.scene.scene_render_surface_shaders import SurfaceKind, generated_shader, surface_fragment
from tatolab.scene.scene_render_targets import COLOR_BLEND

DOME = Path(__file__).resolve().parents[3] / "examples/virtual-set/scenes/textures/studio_small_09_2k.hdr"

#: A coated surface in the specular workflow that glows a little, and a pane of clear glass, each
#: on its own mesh.
SURFACES_USDA = f"""#usda 1.0
(
    upAxis = "Y"
)

def DomeLight "Dome"
{{
    asset inputs:texture:file = @{DOME}@
}}

def Xform "World"
{{
    def Mesh "Coated"
    {{
        rel material:binding = </Looks/Coated>
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
    }}

    def Mesh "Pane"
    {{
        rel material:binding = </Looks/Glass>
        uniform bool doubleSided = 0
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(0, 0, 1), (1, 0, 1), (0, 1, 1)]
    }}
}}

def Scope "Looks"
{{
    def Material "Coated"
    {{
        token outputs:surface.connect = </Looks/Coated/Surface.outputs:surface>

        def Shader "Surface"
        {{
            uniform token info:id = "UsdPreviewSurface"
            color3f inputs:diffuseColor = (0.1, 0.2, 0.3)
            int inputs:useSpecularWorkflow = 1
            color3f inputs:specularColor = (0.9, 0.6, 0.2)
            float inputs:clearcoat = 0.8
            float inputs:clearcoatRoughness = 0.1
            float inputs:ior = 1.33
            float inputs:roughness = 0.4
            color3f inputs:emissiveColor = (0.2, 0, 0)
            token outputs:surface
        }}
    }}

    def Material "Glass"
    {{
        token outputs:surface.connect = </Looks/Glass/Surface.outputs:surface>

        def Shader "Surface"
        {{
            uniform token info:id = "UsdPreviewSurface"
            float inputs:opacity = 0.25
            token inputs:opacityMode = "transparent"
            float inputs:roughness = 0.02
            token outputs:surface
        }}
    }}
}}
"""


#: A triangle bound to no material, in a color of its own, beside one bound.
BARE_AND_BOUND_USDA = """#usda 1.0

def Mesh "Bare"
{
    color3f[] primvars:displayColor = [(0.8, 0.1, 0.1)]
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
}

def Mesh "Bound"
{
    rel material:binding = </Plain>
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(2, 0, 0), (3, 0, 0), (2, 1, 0)]
}

def Material "Plain"
{
    token outputs:surface.connect = </Plain/Surface.outputs:surface>

    def Shader "Surface"
    {
        uniform token info:id = "UsdPreviewSurface"
        token outputs:surface
    }
}
"""


def the_surfaces(tmp_path: Path) -> "_native.SceneStage":
    scene = tmp_path / "surfaces.usda"
    scene.write_text(SURFACES_USDA)
    scratch = tmp_path / "scratch"
    scratch.mkdir()
    return _native.SceneStage(scene, "", scratch)


def value_of(materials: MaterialXMaterials, row: "dict[str, Any]", see_through: bool, values: bytes, member: str) -> "tuple[float, ...]":
    """`member` of `row`'s set of values in a draw's `cbuffer` bytes `values`, as its shader lays
    them out: how many sets it holds, the sets, and the index of each one's material."""
    shader = materials.surfaces.shader(materials.surfaces.kinds[row["index"], see_through])
    slot = materials_drawn(values, shader).index(row["index"])
    laid_out = next(each for each in shader.uniforms.members if each.name == member)
    count = {"float": 1, "integer": 1, "color3": 3, "vector3": 3}[laid_out.type_name]
    kind = "i" if laid_out.type_name == "integer" else "f"
    return struct.unpack_from(f"<{count}{kind}", values, 16 + slot * shader.uniforms.size + laid_out.offset)


def materials_drawn(values: bytes, shader: Any) -> "tuple[int, ...]":
    """The index of the material of each set a draw's `cbuffer` bytes `values` hold."""
    (count,) = struct.unpack_from("<i", values, 0)
    return struct.unpack_from(f"<{count}i", values, 16 + shader.slots * shader.uniforms.size)


def test_each_preview_surface_of_the_stage_is_handed_on_with_every_input_it_draws_with(tmp_path: Path):
    rows = {row["path"]: row for row in the_surfaces(tmp_path).drawing_textures().preview_surface_materials}

    assert set(rows) == {"/Looks/Coated", "/Looks/Glass"}
    coated, glass = rows["/Looks/Coated"], rows["/Looks/Glass"]
    assert coated["inputs"]["useSpecularWorkflow"] == [1]
    assert coated["inputs"]["specularColor"] == pytest.approx([0.9, 0.6, 0.2])
    assert coated["inputs"]["clearcoat"] == pytest.approx([0.8])
    assert coated["inputs"]["clearcoatRoughness"] == pytest.approx([0.1])
    assert coated["inputs"]["ior"] == pytest.approx([1.33])
    assert coated["inputs"]["emissiveColor"] == pytest.approx([0.2, 0.0, 0.0])
    assert coated["opaque"] and not coated["see_through"]
    assert glass["inputs"]["opacity"] == pytest.approx([0.25]) and glass["inputs"]["opacityMode"] == [0]
    assert (glass["opacity"], glass["opacity_mode"], glass["glass"]) == (pytest.approx(0.25), "transparent", True)
    assert glass["see_through"] and not glass["opaque"]


def test_each_surface_draws_through_materialx_s_preview_surface_with_its_own_values(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    rows = {row["path"]: row for row in textures.preview_surface_materials}
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)

    drawn = ready_passes(materials, gpu, textures)

    assert len(gpu.requests) == 2, "the opaque surfaces' shader and the see-through one's, each asked for once"
    opaque_request, see_through_request = sorted(gpu.requests, key=lambda request: "color_blend" in request.arguments)
    assert see_through_request.arguments["color_blend"] == COLOR_BLEND, "laid over what is behind it"
    assert opaque_request.arguments["color_attachment_formats"] == [HDR_COLOR_FORMAT]
    assert see_through_request.arguments["color_attachment_formats"] == COLOR_PASS_OUTPUT_FORMATS
    for request in gpu.requests:
        assert request.arguments["depth_test"] == "greater_or_equal" and request.arguments["depth_write"] is False
    assert "IMP_UsdPreviewSurface_surfaceshader" in opaque_request.arguments["fragment_source"], "MaterialX's own definition"
    assert "if (material_of(fragment) !=" not in opaque_request.arguments["fragment_source"], "one shader draws every surface"
    assert "drawn_slot = slot_of_the_material(material_of(fragment));" in opaque_request.arguments["fragment_source"]
    coated_draw, glass_draw = drawn
    assert len(gpu.index_buffers) == 2, "every draw reads one index buffer, and one of what is in view"
    assert coated_draw.arguments["index_buffer"] is glass_draw.arguments["index_buffer"] is gpu.index_buffers[0]
    (coated_first, coated_count), = rows["/Looks/Coated"]["opaque"]
    assert (coated_draw.arguments["first_index"], coated_draw.arguments["index_count"]) == (0, 3)
    assert gpu.index_buffers[0].indices(0, 3) == tuple(range(coated_first, coated_first + coated_count))
    first, count, _middle = rows["/Looks/Glass"]["see_through"][0]
    assert corners_drawn(glass_draw) == (3, count)
    assert gpu.index_buffers[0].indices(3, count) == tuple(range(first, first + count)), "the pane's corners"
    behind = {"behind_the_glass": "behind", "behind_the_glass_nearness": "nearness", "behind_the_glass_video": "shown behind"}
    far_sides = {FAR_SIDES_BINDING, FAR_SIDES_NEARNESS_BINDING}
    assert set(coated_draw.arguments["bindings"]) == set(StandInKernel().binding_names) - set(behind) - far_sides
    assert {name: glass_draw.arguments["bindings"].get(name) for name in behind} == behind, "the glass alone reads it"
    coated_values = values_of_the_draw(coated_draw)
    coated = rows["/Looks/Coated"]
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_useSpecularWorkflow") == (1,)
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_specularColor") == pytest.approx((0.9, 0.6, 0.2))
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_clearcoat") == pytest.approx((0.8,))
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_clearcoatRoughness") == pytest.approx((0.1,))
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_ior") == pytest.approx((1.33,))
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_emissiveColor") == pytest.approx((0.2, 0.0, 0.0))
    glass_values = values_of_the_draw(glass_draw)
    glass = rows["/Looks/Glass"]
    assert value_of(materials, glass, True, glass_values, "usd_preview_surface_opacity") == pytest.approx((0.25,))
    assert value_of(materials, glass, True, glass_values, "usd_preview_surface_opacityMode") == (0,)


def test_an_edited_input_reaches_the_shader_s_values_without_another_shader(tmp_path: Path):
    stage = the_surfaces(tmp_path)
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, stage.drawing_textures())

    stage.set_material_input("/World/Coated", "roughness", 0.9)
    stage.drive("/Looks/Glass/Surface", "inputs:opacity", 0.6)
    textures = stage.drawing_textures()
    coated_draw, glass_draw = ready_passes(materials, gpu, textures)

    rows = {row["path"]: row for row in textures.preview_surface_materials}
    coated_values = values_of_the_draw(coated_draw)
    assert value_of(materials, rows["/Looks/Coated"], False, coated_values, "usd_preview_surface_roughness") == pytest.approx((0.9,))
    glass_values = values_of_the_draw(glass_draw)
    assert value_of(materials, rows["/Looks/Glass"], True, glass_values, "usd_preview_surface_opacity") == pytest.approx((0.6,))
    assert len(gpu.requests) == 2, "no shader is generated or built again"
    assert len(gpu.index_buffers) == 2, "the index buffer is kept, and what is in view of it"


def test_the_index_buffer_is_made_again_only_for_other_corners(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    made: "list[list[tuple[int, int]]]" = []
    indices_of = scene_render_surfaces.indices_of
    monkeypatch.setattr(
        scene_render_surfaces, "indices_of", lambda corners, vertices: made.append(corners) or indices_of(corners, vertices)
    )
    stage = the_surfaces(tmp_path)
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, stage.drawing_textures())
    ready_passes(materials, gpu, stage.drawing_textures())
    assert len(made) == 1, "the frames after the first make no indices, though the drawing was made again"

    surfaces, (held, _in_view) = materials.in_the_picture, gpu.index_buffers
    vertices = materials.meshes.vertex_of.vertices
    write, drawn = held.write, bytes(held.data)

    def fails(data: bytes, offset: int = 0) -> None:
        raise RuntimeError("the write failed")

    held.write = fails
    with pytest.raises(RuntimeError, match="the write failed"):
        surfaces._index_buffer_holding(gpu, [(3, 3), (0, 3)], vertices)
    held.write = write
    assert surfaces._index_buffer_holding(gpu, [(3, 3), (0, 3)], vertices) is held
    assert held.indices(0, 6) == (3, 4, 5, 0, 1, 2)
    surfaces._index_buffer_holding(gpu, made[0], vertices)
    assert bytes(held.data) == drawn, "a write that failed leaves no corners taken as held"


def test_the_surfaces_are_drawn_matte_until_each_one_s_kernel_is_ready(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)

    opaque, over = passes_until(materials, gpu, textures, lambda drawn: len(gpu.requests) == 2)
    assert [opaque.kernel.label, over.kernel.label] == ["scene-render-matte", "scene-render-matte see-through"]
    (opaque_request,) = [request for request in gpu.requests if "color_blend" not in request.arguments]
    opaque_request.state = "ready"
    opaque, over = drawn_by(materials, gpu, textures)
    assert opaque.kernel is opaque_request.built, "each kind is drawn through its own shader once it is ready"
    assert is_matte(over)
    assert not any(is_matte(each) for each in ready_passes(materials, gpu, textures))


def test_a_shader_that_cannot_be_built_leaves_its_surfaces_matte_and_the_others_as_they_are(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(materialx_module.log, "warning", lambda message, **attrs: warned.append(message))
    textures = the_surfaces(tmp_path).drawing_textures()
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    passes_until(materials, gpu, textures, lambda drawn: len(gpu.requests) == 2)
    opaque_request, glass_request = sorted(gpu.requests, key=lambda request: "color_blend" in request.arguments)
    opaque_request.state, opaque_request.refusal = "refused", "slangc said no"
    glass_request.state = "ready"

    for _ in range(2):
        opaque, _copied, glass = drawn_by(materials, gpu, textures)
        assert is_matte(opaque) and glass.kernel is glass_request.built
    assert warned == [
        "Scene Render draws the UsdPreviewSurface surfaces reading no texture matte: slangc said no"
    ]


def test_meshes_bound_to_no_material_are_drawn_in_their_own_color_through_the_same_shader(tmp_path: Path):
    scene = tmp_path / "bare.usda"
    scene.write_text(BARE_AND_BOUND_USDA)
    (tmp_path / "scratch").mkdir()
    textures = _native.SceneStage(scene, "", tmp_path / "scratch").drawing_textures()
    rows = {row["index"]: row for row in textures.preview_surface_materials}
    assert set(rows) == {-1, 0}, "the one bound to none beside the one bound"
    gpu = StandInGpu()

    materials = a_scene_render_s_materials(gpu)
    (drawn,) = ready_passes(materials, gpu, textures)

    assert drawn.arguments["index_count"] == 6, "one draw draws both"
    (request,) = gpu.requests
    assert "surface_tint" in request.arguments["fragment_source"]
    shader = materials.surfaces.shader(materials.surfaces.kinds[-1, False])
    assert materials_drawn(values_of_the_draw(drawn), shader) == (-1, 0)


def test_surfaces_past_what_one_kernel_draws_in_a_batch_are_drawn_by_another(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    row = next(row for row in textures.preview_surface_materials if row["path"] == "/Looks/Coated")
    draws, a_draw = DRAWS_OF_ONE_KERNEL_IN_A_BATCH + 2, MOST_SURFACES_A_DRAW
    many = [{**row, "index": 40 * at, "opaque": [(3 * at, 3)]} for at in range(draws * a_draw)]
    drawing = SimpleNamespace(preview_surface_materials=many, materialx_materials=[], see_through=[], images_read=([], []), meshes_shown=SHOWN_ANYWHERE, **NO_LIGHTS, **NO_VERTEX_SHARED)

    passes_until(materials, gpu, drawing, lambda drawn: bool(gpu.requests))
    gpu.requests[0].state = "ready"
    first = passes_until(materials, gpu, drawing, lambda drawn: len(gpu.requests) == 2)
    assert [is_matte(each) for each in first] == [False] * DRAWS_OF_ONE_KERNEL_IN_A_BATCH + [True], (
        "those past the first kernel's draws wait matte in one"
    )
    assert first[-1].arguments["index_count"] == 2 * a_draw * 3
    drawn = ready_passes(materials, gpu, drawing)

    drawn_with = Counter(each.kernel.label for each in drawn)
    assert list(drawn_with.values()) == [DRAWS_OF_ONE_KERNEL_IN_A_BATCH, 2]
    one, other = gpu.requests
    assert {name for name in one.arguments if one.arguments[name] != other.arguments[name]} == {"label"}


def test_an_input_reading_an_image_past_those_the_shaders_read_is_drawn_as_if_it_were_white(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
):
    warned: "list[str]" = []
    monkeypatch.setattr(materialx_module.log, "warning", lambda message, **attrs: warned.append(message))
    textures = the_surfaces(tmp_path).drawing_textures()
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    row = next(row for row in textures.preview_surface_materials if row["path"] == "/Looks/Coated")
    most = _native.DrawingTextures.MOST_IMAGES
    read = {"image": most, "channel": "g", "scale": [0.5] * 4, "bias": [0.25] * 4, "srgb": False, "wrap": ("clamp", "clamp")}
    past = {**row, "inputs": {**row["inputs"], "roughness": read}}
    drawing = SimpleNamespace(preview_surface_materials=[past], materialx_materials=[], see_through=[], images_read=([], []), meshes_shown=SHOWN_ANYWHERE, **NO_LIGHTS, **NO_VERTEX_SHARED)

    (drawn,) = ready_passes(materials, gpu, drawing)

    values = values_of_the_draw(drawn)
    assert value_of(materials, row, False, values, "usd_preview_surface_roughness") == pytest.approx((0.75,))
    assert warned == [f"Scene Render draws roughness of /Looks/Coated without its image, past the first {most}"]


def test_a_texture_read_is_the_drawing_s_image_through_its_scale_bias_and_wrap():
    rough = {"image": 7, "channel": "g", "scale": [0.5] * 4, "bias": [0.25] * 4, "srgb": False, "wrap": ("clamp", "mirror")}
    row = {"model": "UsdPreviewSurface", "inputs": {"roughness": rough, "opacity": [1.0], "opacityMode": [1]}}
    shader = generated_preview_surface_shader((TextureFed("roughness", "g", False),), False)

    values = shader.uniforms.packed(values_of(shader, row))

    def member(name: str, kind: str, count: int = 1) -> "tuple[Any, ...]":
        laid_out = next(each for each in shader.uniforms.members if each.name == name)
        return struct.unpack_from(f"<{count}{kind}", values, laid_out.offset)

    assert "    int roughness_texture_file_image;" in shader.pixel_source and shader.slots > 1
    assert member("roughness_texture_file_image", "i") == (7,)
    assert member("roughness_texture_scale", "f", 4) == (0.5,) * 4
    assert member("roughness_texture_bias", "f", 4) == (0.25,) * 4
    assert member("roughness_texture_wrapS", "i") + member("roughness_texture_wrapT", "i") == (1, 3)
    assert member("usd_preview_surface_opacityMode", "i") == (1,)
    assert member("geomprop_UV0_index", "i") == (0,)


@pytest.mark.parametrize("glass", [False, True])
def test_a_see_through_surface_s_shader_has_one_entry_point_and_calls_no_other(glass: bool):
    # Slang reads the layout of the inputs of every function naming a stage, which one that is
    # called has none of: its compile crashed or never ended.
    leaves = SurfaceShape((TextureFed("diffuseColor", "rgb", True), TextureFed("opacity", "a", False)), "UsdPreviewSurface", glass)
    kind = SurfaceKind(leaves, see_through=True)

    source = surface_fragment(kind, generated_shader(kind), BINDINGS)

    assert source.count("[shader(") <= 1
    assert '[shader("fragment")]' not in source.split("float4 light_drawn(")[0].splitlines()[-2:]
    assert source.count("light_drawn(") == 2


def test_an_srgb_color_s_scale_and_bias_are_of_its_linear_color():
    scale, bias = [0.5, 0.25, 0.125, 1.0], [0.0, 0.5, 0.25, 0.0]
    color = {"image": 7, "channel": "rgb", "scale": scale, "bias": bias, "srgb": True, "wrap": ("clamp", "mirror")}
    shader = generated_preview_surface_shader((TextureFed("diffuseColor", "rgb", True),), False)

    held = values_of(shader, {"model": "UsdPreviewSurface", "inputs": {"diffuseColor": color}})

    assert held["diffuseColor_scaled_in2"] == (0.5, 0.25, 0.125) and held["diffuseColor_biased_in2"] == (0.0, 0.5, 0.25)
    assert not held.keys() & {"diffuseColor_texture_scale", "diffuseColor_texture_bias"}
    entry = shader.pixel_source[shader.pixel_source.rindex("float3 diffuseColor_texture_rgb =") :]
    steps = ("NG_srgb_texture_to_lin_rec709_color3(", " * diffuseColor_scaled_in2;", " + diffuseColor_biased_in2;")
    assert sorted(steps, key=entry.index) == list(steps)


def test_the_glass_is_drawn_after_the_opaque_surfaces_over_a_copy_of_the_light_behind_it(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)

    opaque, *over = drawn_by(materials, gpu, textures)

    assert [opaque.kernel] == [request.built for request in gpu.requests if "color_blend" not in request.arguments]
    (glass,) = [request.built for request in gpu.requests if "color_blend" in request.arguments]
    assert [each.kernel for each in over] == [gpu.behind_the_glass.built, glass], (
        "the light behind the glass is copied, then the glass is drawn"
    )
    copied, drawn = over
    assert copied.arguments["bindings"] == {"light_so_far": "hdr", "shown_so_far": "shown"}
    assert copied.arguments["color_targets"] == ["behind", "shown behind"]
    assert drawn.arguments["color_targets"] == ["hdr", "shown", "video"], "it hides a card's video as it hides light"
    assert drawn.arguments["bindings"]["behind_the_glass_video"] == "shown behind", "never what it draws into"


def test_the_eye_s_position_is_written_into_the_values_each_frame_it_moves_and_nothing_piles_up(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    rows = {row["path"]: row for row in textures.preview_surface_materials}
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)

    for step in range(5):
        opaque, *_over = drawn_by(materials, gpu, textures, view_from((float(step), 0.5, 5.0)))
        values = values_of_the_draw(opaque)
        assert value_of(materials, rows["/Looks/Coated"], False, values, "u_viewPosition") == pytest.approx((float(step), 0.5, 5.0))
    assert len(materials.in_the_picture._values_of_draws) == 2, "one set of values for each draw, whatever the eye did"


def test_a_pass_holds_from_frame_to_frame_until_something_it_draws_with_changes(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    textures = the_surfaces(tmp_path).drawing_textures()
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)

    def drawn(eye: "tuple[float, float, float]" = (0.0, 0.5, 5.0)) -> "list[Any]":
        return [each for each in drawn_by(materials, gpu, textures, view_from(eye)) if not copies_what_is_behind(each)]

    first = drawn()
    assert all(map(is_, first, drawn())), "nothing changed"
    assert all(map(is_, first, drawn((1.0, 0.5, 5.0)))), "the eye moved, and what lies before what did not"

    lent, other = object(), {**DRAW_ARGUMENTS["bindings"], "images": ["another image"]}
    monkeypatch.setitem(DRAW_ARGUMENTS, "vertex_buffers", [lent])
    moved = drawn()
    assert all(each.arguments["vertex_buffers"] == [lent] for each in moved), "another vertex buffer"
    monkeypatch.setitem(DRAW_ARGUMENTS, "bindings", other)
    assert [each.arguments["bindings"]["images"] for each in drawn()] == [{0: "another image"}] * len(moved)
    other["images"][0] = "written into the same list"
    assert [each.arguments["bindings"]["images"] for each in drawn()] == [{0: "written into the same list"}] * len(moved)


def test_the_project_s_own_shadows_reach_every_surface_s_shader_which_draws_as_before_until_built(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)
    built_in = len(gpu.requests)

    def passes(shadow_read: "str | None") -> "list[Any]":
        materials.own_shadows.follow(shadow_read)
        return [drawn.kernel for drawn in drawn_by(materials, gpu, textures) if not copies_what_is_behind(drawn)]

    before = passes(None)
    for _ in range(1 + built_in):
        assert passes("// the project's shadows") == before
    own = gpu.requests[built_in:]
    assert len(own) == built_in, "one for each surface's shader"
    for request, one in zip(own, gpu.requests):
        assert "// the project's shadows" in request.arguments["fragment_source"]
        assert "shadow_reaching(uint light" not in request.arguments["fragment_source"]
        assert ("behind_the_glass" in request.arguments["fragment_source"]) == ("color_blend" in request.arguments)
        assert set(request.arguments) == set(one.arguments)
        differs = {name for name in request.arguments if request.arguments[name] != one.arguments[name]}
        assert differs == {"fragment_source", "label"}
        request.state = "ready"

    assert set(passes("// the project's shadows")) == {request.built for request in own}
    assert passes(None) == before


@pytest.mark.parametrize(
    ("model", "not_metal", "metal"),
    [
        ("UsdPreviewSurface", "specular_bsdf2_out", "metalness_metal_bsdf_out"),
        ("gltf_pbr", "reflection_bsdf_out", "metal_bsdf_out"),
    ],
)
def test_a_surface_works_out_its_metal_only_where_it_is_metal(model: str, not_metal: str, metal: str):
    source = generated_preview_surface_shader((), False, model).pixel_source

    def runs_where(part: str) -> "set[str]":
        lines = [line.strip() for line in source.split("\n") if line.endswith(f", {part});") and "<CLOSURE_TYPE_" in line]
        assert len(lines) == 3, "once for the lights, the surroundings and what shows through"
        return {line[: line.index(" mx_")] for line in lines}

    if model == "gltf_pbr":
        assert runs_where(metal) == {"if (metallic > 0.0)"}
        assert runs_where(not_metal) == runs_where("diffuse_bsdf_out") == {"if (metallic < 1.0)"}
    else:
        assert runs_where(metal) == {"if (useSpecularWorkflow == 0)"}, "its weight is the metal's share"
        assert runs_where(not_metal) == {"if (useSpecularWorkflow == 0 && metallic < 1.0)"}
        assert runs_where("specular_bsdf1_out") == {"if (useSpecularWorkflow != 0)"}
