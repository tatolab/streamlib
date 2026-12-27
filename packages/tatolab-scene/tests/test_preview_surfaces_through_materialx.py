# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Every Preview Surface a Scene Render opens is translated to MaterialX's own `UsdPreviewSurface`
and drawn through the shader MaterialX writes for it, its specular workflow, clearcoat, index of
refraction, opacity and emission among its values, and the color pass leaves it to that shader
once every surface's kernel is ready. A value edited or driven on the stage reaches the shader's
values without another shader."""

from __future__ import annotations

import struct
import time
from pathlib import Path
from typing import Any

import pytest

import tatolab.scene.scene_render_materialx as materialx_module
from tatolab.scene import _native, scene_render_preview_surfaces
from tatolab.scene.preview_surface_materialx import (
    FLAG_PREVIEW_SURFACES_THROUGH_MATERIALX,
    generated_preview_surface_shader,
    shape_of,
    values_of,
)
from tatolab.scene.scene_render_frame_passes import (
    BEHIND_THE_GLASS,
    NEARNESS_BEHIND_THE_GLASS,
    DEPTH_ATTACHMENT,
    HDR_COLOR,
    HDR_COLOR_FORMAT,
    NEARNESS,
    SHOWN_AS_IT_ARRIVES,
)
from tatolab.scene.scene_render_materialx import MaterialXMaterials
from tatolab.scene.scene_render_push_constants import push_constants
from tatolab.scene.scene_render_see_through import LaidOverTurn
from tatolab.scene.scene_render_shaders import SCENE_RENDER_COLOR_FRAGMENT_SLANG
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


class StandInKernel:
    binding_names = [
        "records",
        "images",
        "environment_specular",
        "environment_irradiance",
        "shadow_views",
        "shadow_atlas",
        "ambient_occlusion",
        "behind_the_glass",
        "behind_the_glass_nearness",
        "behind_the_glass_video",
        "pixelCB",
    ]


class StandInRequest:
    def __init__(self, arguments: "dict[str, Any]") -> None:
        self.arguments = arguments
        self.state = "building"
        self.refusal: "str | None" = None
        self.built = StandInKernel()

    def kernel(self) -> StandInKernel:
        assert self.state == "ready"
        return self.built


class StandInBuffer:
    def __init__(self, data: bytes) -> None:
        self.data = bytearray(data)
        self.byte_size = len(data)

    def write(self, data: bytes, offset: int = 0) -> None:
        assert offset + len(data) <= self.byte_size
        self.data[offset : offset + len(data)] = data

    def indices(self, first: int, count: int) -> "tuple[int, ...]":
        return struct.unpack_from(f"<{count}I", self.data, 4 * first)


class StandInGpu:
    def __init__(self) -> None:
        self.requests: "list[StandInRequest]" = []
        self.index_buffers: "list[StandInBuffer]" = []

    def request_graphics_kernel(self, **arguments: Any) -> StandInRequest:
        if arguments["label"] == "scene-render-behind-the-glass":
            self.behind_the_glass = StandInRequest(arguments)
            self.behind_the_glass.state = "ready"
            return self.behind_the_glass
        self.requests.append(StandInRequest(arguments))
        return self.requests[-1]

    def create_geometry_buffer(self, data: bytes, usage: "list[str]") -> StandInBuffer:
        assert usage == ["index"]
        self.index_buffers.append(StandInBuffer(data))
        return self.index_buffers[-1]


DRAW_ARGUMENTS = {
    "bindings": {"records": "records-texture", "images": ["image"], "deformations": "deformations-texture"},
    "vertex_buffers": ["vertices"],
    "index_buffer": "indices",
    "index_type": "uint32",
    "index_count": 9,
}
TARGETS = {
    HDR_COLOR: "hdr",
    DEPTH_ATTACHMENT: "depth",
    BEHIND_THE_GLASS: "behind",
    NEARNESS_BEHIND_THE_GLASS: "nearness behind",
    NEARNESS: "nearness",
    SHOWN_AS_IT_ARRIVES: "video",
}
LIT_BY = {
    "environment_specular": "specular-cube",
    "environment_irradiance": "irradiance-cube",
    "shadow_views": "views",
    "shadow_atlas": "atlas",
    "ambient_occlusion": "occlusion",
    "area_light_table": "table",
}
VIEW = ((), (0.0, 0.0, 5.0), (0.0, 0.0, -1.0), 0.1, 100.0, False)


@pytest.fixture(autouse=True)
def quiet(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(materialx_module.log, "info", lambda message, **attrs: None)


def the_surfaces(tmp_path: Path) -> "_native.SceneStage":
    scene = tmp_path / "surfaces.usda"
    scene.write_text(SURFACES_USDA)
    scratch = tmp_path / "scratch"
    scratch.mkdir()
    return _native.SceneStage(scene, "", scratch)


def a_scene_render_s_materials() -> MaterialXMaterials:
    return MaterialXMaterials(
        {"vertex_source": "vertex", "push_constant_size": 4, "vertex_input": [], "depth_test": "less", "cull_mode": "none", "samplers": {"images": {"filter": "linear"}, "clamped_images": {}}}
    )


def no_color_laid_over(indices: "tuple[int, int] | None", with_the_copies: bool) -> "list[Any]":
    """The color pass's second part, left out."""
    return []


def ready_passes(materials: MaterialXMaterials, gpu: StandInGpu, textures: Any) -> "list[Any]":
    """The passes once every kernel the surfaces ask for is built."""
    deadline = time.monotonic() + 30.0
    while not materials.preview_surfaces_ready(gpu, textures, VIEW, 7):
        for request in gpu.requests:
            request.state = "ready"
        assert time.monotonic() < deadline, "the surfaces' kernels were never all ready"
        time.sleep(0.01)
    under, over = materials.passes(gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW, no_color_laid_over)
    return under + [each for each in over if not copies_what_is_behind(each)]


def copies_what_is_behind(drawn: Any) -> bool:
    """Whether `drawn` copies the light behind the glass rather than drawing a surface."""
    return drawn.arguments["color_targets"] == [TARGETS[BEHIND_THE_GLASS]]


def value_of(materials: MaterialXMaterials, row: "dict[str, Any]", see_through: bool, values: bytes, member: str) -> "tuple[float, ...]":
    """`member` of `row`'s set of values in a draw's `cbuffer` bytes `values`, as its shader lays
    them out: the index of the draw's first material, then a set for each material from it."""
    shader = materials.preview_surfaces._generated[(shape_of(row), see_through)].result()[0]
    (first_material,) = struct.unpack_from("<i", values, 0)
    laid_out = next(each for each in shader.uniforms.members if each.name == member)
    count = {"float": 1, "integer": 1, "color3": 3, "vector3": 3}[laid_out.type_name]
    kind = "i" if laid_out.type_name == "integer" else "f"
    at = 16 + (row["index"] - first_material) * shader.uniforms.size + laid_out.offset
    return struct.unpack_from(f"<{count}{kind}", values, at)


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
    gpu, materials = StandInGpu(), a_scene_render_s_materials()

    drawn = ready_passes(materials, gpu, textures)

    assert len(gpu.requests) == 2, "the opaque surfaces' shader and the see-through one's, each asked for once"
    opaque_request, see_through_request = sorted(gpu.requests, key=lambda request: "color_blend" in request.arguments)
    assert see_through_request.arguments["color_blend"] == COLOR_BLEND, "laid over what is behind it"
    for request in gpu.requests:
        assert request.arguments["color_attachment_formats"] == [HDR_COLOR_FORMAT]
        assert request.arguments["depth_test"] == "less_or_equal" and request.arguments["depth_write"] is False
    assert "IMP_UsdPreviewSurface_surfaceshader" in opaque_request.arguments["fragment_source"], "MaterialX's own definition"
    assert "if (material_of(fragment) !=" not in opaque_request.arguments["fragment_source"], "one shader draws every surface"
    assert "drawn_slot = material_of(fragment) - first_material;" in opaque_request.arguments["fragment_source"]
    coated_draw, glass_draw = drawn
    assert len(gpu.index_buffers) == 1, "every draw reads one index buffer"
    assert coated_draw.arguments["index_buffer"] is glass_draw.arguments["index_buffer"] is gpu.index_buffers[0]
    (coated_first, coated_count), = rows["/Looks/Coated"]["opaque"]
    assert (coated_draw.arguments["first_index"], coated_draw.arguments["index_count"]) == (0, 3)
    assert gpu.index_buffers[0].indices(0, 3) == tuple(range(coated_first, coated_first + coated_count))
    first, count, _middle = rows["/Looks/Glass"]["see_through"][0]
    assert (glass_draw.arguments["first_index"], glass_draw.arguments["index_count"]) == (3, count)
    assert gpu.index_buffers[0].indices(3, count) == tuple(range(first, first + count)), "the pane's corners"
    behind = {"behind_the_glass": "behind", "behind_the_glass_nearness": "nearness", "behind_the_glass_video": "video"}
    assert set(coated_draw.arguments["bindings"]) == set(StandInKernel.binding_names) - set(behind)
    assert {name: glass_draw.arguments["bindings"].get(name) for name in behind} == behind, "the glass alone reads it"
    coated_values = coated_draw.arguments["bindings"]["pixelCB"]
    coated = rows["/Looks/Coated"]
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_useSpecularWorkflow") == (1,)
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_specularColor") == pytest.approx((0.9, 0.6, 0.2))
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_clearcoat") == pytest.approx((0.8,))
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_clearcoatRoughness") == pytest.approx((0.1,))
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_ior") == pytest.approx((1.33,))
    assert value_of(materials, coated, False, coated_values, "usd_preview_surface_emissiveColor") == pytest.approx((0.2, 0.0, 0.0))
    glass_values = glass_draw.arguments["bindings"]["pixelCB"]
    glass = rows["/Looks/Glass"]
    assert value_of(materials, glass, True, glass_values, "usd_preview_surface_opacity") == pytest.approx((0.25,))
    assert value_of(materials, glass, True, glass_values, "usd_preview_surface_opacityMode") == (0,)


def test_an_edited_input_reaches_the_shader_s_values_without_another_shader(tmp_path: Path):
    stage = the_surfaces(tmp_path)
    gpu, materials = StandInGpu(), a_scene_render_s_materials()
    ready_passes(materials, gpu, stage.drawing_textures())

    stage.set_material_input("/World/Coated", "roughness", 0.9)
    stage.drive("/Looks/Glass/Surface", "inputs:opacity", 0.6)
    textures = stage.drawing_textures()
    coated_draw, glass_draw = ready_passes(materials, gpu, textures)

    rows = {row["path"]: row for row in textures.preview_surface_materials}
    coated_values = coated_draw.arguments["bindings"]["pixelCB"]
    assert value_of(materials, rows["/Looks/Coated"], False, coated_values, "usd_preview_surface_roughness") == pytest.approx((0.9,))
    glass_values = glass_draw.arguments["bindings"]["pixelCB"]
    assert value_of(materials, rows["/Looks/Glass"], True, glass_values, "usd_preview_surface_opacity") == pytest.approx((0.6,))
    assert len(gpu.requests) == 2, "no shader is generated or built again"
    assert len(gpu.index_buffers) == 1, "the index buffer is kept"


def test_the_index_buffer_is_made_again_only_for_other_corners(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    made: "list[list[tuple[int, int]]]" = []
    indices_of = scene_render_preview_surfaces.indices_of
    monkeypatch.setattr(
        scene_render_preview_surfaces, "indices_of", lambda corners: made.append(corners) or indices_of(corners)
    )
    stage = the_surfaces(tmp_path)
    gpu, materials = StandInGpu(), a_scene_render_s_materials()
    ready_passes(materials, gpu, stage.drawing_textures())
    ready_passes(materials, gpu, stage.drawing_textures())
    assert len(made) == 1, "the frames after the first make no indices, though the drawing was made again"

    surfaces, (held,) = materials.preview_surfaces, gpu.index_buffers
    write, drawn = held.write, bytes(held.data)

    def fails(data: bytes, offset: int = 0) -> None:
        raise RuntimeError("the write failed")

    held.write = fails
    with pytest.raises(RuntimeError, match="the write failed"):
        surfaces._index_buffer_holding(gpu, [(3, 3), (0, 3)])
    held.write = write
    assert surfaces._index_buffer_holding(gpu, [(3, 3), (0, 3)]) is held
    assert held.indices(0, 6) == (3, 4, 5, 0, 1, 2)
    surfaces._index_buffer_holding(gpu, made[0])
    assert bytes(held.data) == drawn, "a write that failed leaves no corners taken as held"


def test_the_color_pass_leaves_the_surfaces_to_materialx_once_every_kernel_is_ready(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    gpu, materials = StandInGpu(), a_scene_render_s_materials()

    assert materials.preview_surfaces_ready(gpu, textures, VIEW, 7) is False, "nothing is ready the first frame"
    assert materials.passes(gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW, no_color_laid_over) == ([], [])
    ready_passes(materials, gpu, textures)

    flags = struct.unpack_from("<I", push_constants(textures, textures.view(64, 32), preview_surfaces_through_materialx=True), 4 * 16 + 4 * 3 + 4 + 4 * 3 + 4 * 2 + 4 * 2)[0]
    assert flags & FLAG_PREVIEW_SURFACES_THROUGH_MATERIALX
    assert "if (left_to_materialx(fragment)) return" in SCENE_RENDER_COLOR_FRAGMENT_SLANG
    records = struct.unpack(f"<{len(textures.records) // 4}f", textures.records)
    translated = [records[4 * (textures.first_material_texel + index * _native.DrawingTextures.TEXELS_PER_MATERIAL) + 2] for index in range(2)]
    assert translated == [1.0, 1.0]


def test_a_shader_that_cannot_be_built_leaves_every_surface_to_the_color_pass(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warned: "list[str]" = []
    monkeypatch.setattr(materialx_module.log, "warning", lambda message, **attrs: warned.append(message))
    textures = the_surfaces(tmp_path).drawing_textures()
    gpu, materials = StandInGpu(), a_scene_render_s_materials()

    deadline = time.monotonic() + 30.0
    while len(gpu.requests) < 2:
        materials.preview_surfaces_ready(gpu, textures, VIEW, 7)
        assert time.monotonic() < deadline
        time.sleep(0.01)
    gpu.requests[0].state, gpu.requests[0].refusal = "refused", "slangc said no"
    gpu.requests[1].state = "ready"

    assert materials.preview_surfaces_ready(gpu, textures, VIEW, 7) is False
    assert materials.passes(gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW, no_color_laid_over) == ([], [])
    assert warned == ["Scene Render draws its Preview Surfaces in its own shading: slangc said no"]


def test_a_texture_read_is_the_drawing_s_image_through_its_scale_bias_and_wrap():
    rough = {"image": 7, "channel": "g", "scale": [0.5] * 4, "bias": [0.25] * 4, "srgb": False, "wrap": ("clamp", "mirror")}
    row = {"model": "UsdPreviewSurface", "inputs": {"roughness": rough, "opacity": [1.0], "opacityMode": [1]}}
    shader = generated_preview_surface_shader((("roughness", "g", False),), False)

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


def test_an_srgb_color_s_scale_and_bias_are_of_its_linear_color():
    scale, bias = [0.5, 0.25, 0.125, 1.0], [0.0, 0.5, 0.25, 0.0]
    color = {"image": 7, "channel": "rgb", "scale": scale, "bias": bias, "srgb": True, "wrap": ("clamp", "mirror")}
    shader = generated_preview_surface_shader((("diffuseColor", "rgb", True),), False)

    held = values_of(shader, {"model": "UsdPreviewSurface", "inputs": {"diffuseColor": color}})

    assert held["diffuseColor_scaled_in2"] == (0.5, 0.25, 0.125) and held["diffuseColor_biased_in2"] == (0.0, 0.5, 0.25)
    assert not held.keys() & {"diffuseColor_texture_scale", "diffuseColor_texture_bias"}
    entry = shader.pixel_source[shader.pixel_source.rindex("float3 diffuseColor_texture_rgb =") :]
    steps = ("NG_srgb_texture_to_lin_rec709_color3(", " * diffuseColor_scaled_in2;", " + diffuseColor_biased_in2;")
    assert sorted(steps, key=entry.index) == list(steps)


def test_the_opaque_surfaces_are_drawn_before_and_the_see_through_ones_after_the_color_pass_s_second_part(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    gpu, materials = StandInGpu(), a_scene_render_s_materials()
    ready_passes(materials, gpu, textures)

    under, over = materials.passes(gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW, no_color_laid_over)

    assert [each.kernel for each in under] == [request.built for request in gpu.requests if "color_blend" not in request.arguments]
    (glass,) = [request.built for request in gpu.requests if "color_blend" in request.arguments]
    assert [each.kernel for each in over] == [gpu.behind_the_glass.built, glass], (
        "the light behind the glass is copied, then the glass is drawn"
    )
    copied, _drawn = over
    assert copied.arguments["bindings"] == {"light_so_far": "hdr"}
    assert copied.arguments["color_targets"] == ["behind"]


def test_each_layer_of_glass_shows_the_one_behind_it_however_many_draws_a_layer_takes(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    materials = a_scene_render_s_materials()
    ready_passes(materials, StandInGpu(), textures)
    row = next(row for row in textures.preview_surface_materials if row["path"] == "/Looks/Glass")
    _first, count, _middle = row["see_through"][0]
    # Eight panes, the farthest first, whose second material is past the slots of the first's draw.
    panes = {at: ({**row, "index": index}, at, count) for at, index in enumerate((0, 16, 1, 2, 3, 4, 5, 6))}

    draws = materials.preview_surfaces._laid_over([LaidOverTurn(None, list(panes))], panes, 4)

    assert [(list(draw.rows), draw.copied_before) for draw in draws] == [
        ([0], True), ([16], False), ([1, 2], True), ([3, 4], True), ([5, 6], True)
    ]

    in_two_turns = [LaidOverTurn(None, [0, 2, 3]), LaidOverTurn((0, 3), [4, 5, 6, 7])]
    draws = materials.preview_surfaces._laid_over(in_two_turns, panes, 1)
    assert [(list(draw.rows), draw.copied_before, draw.turn) for draw in draws] == [([0, 1, 2], True, 0), ([3, 4, 5, 6], True, 1)], (
        "glass drawn after what the color pass draws shows it, however few the layers"
    )


def test_the_eye_s_position_is_written_into_the_values_each_frame_it_moves_and_nothing_piles_up(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    rows = {row["path"]: row for row in textures.preview_surface_materials}
    gpu, materials = StandInGpu(), a_scene_render_s_materials()
    ready_passes(materials, gpu, textures)

    for step in range(5):
        view = ((), (float(step), 0.5, 5.0), (0.0, 0.0, -1.0), 0.1, 100.0, False)
        under, _over = materials.passes(gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, view, no_color_laid_over)
        values = under[0].arguments["bindings"]["pixelCB"]
        assert value_of(materials, rows["/Looks/Coated"], False, values, "u_viewPosition") == pytest.approx((float(step), 0.5, 5.0))
    assert len(materials.preview_surfaces._values_of_draws) == 2, "one set of values for each draw, whatever the eye did"


def test_the_project_s_own_shadows_reach_every_surface_s_shader_which_draws_as_before_until_built(tmp_path: Path):
    textures = the_surfaces(tmp_path).drawing_textures()
    materials, gpu = a_scene_render_s_materials(), StandInGpu()
    ready_passes(materials, gpu, textures)
    built_in = len(gpu.requests)

    def passes(shadow_read: "str | None") -> "list[Any]":
        materials.own_shadows.follow(shadow_read)
        assert materials.preview_surfaces_ready(gpu, textures, VIEW, 7)
        under, over = materials.passes(gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW, no_color_laid_over)
        return [drawn.kernel for drawn in under + over if drawn.kernel is not gpu.behind_the_glass.built]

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
