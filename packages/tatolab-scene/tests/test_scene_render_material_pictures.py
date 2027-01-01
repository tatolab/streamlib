# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A live picture wired into `material_pictures` is copied in on the GPU ahead of the passes and
read by the material input its element names, a MaterialX document's image or a Preview Surface's
input, which reads its file or value again once the wire is gone."""

from __future__ import annotations

import struct
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest
import tatolab.scene.scene_render as scene_render_module
from materialx_stand_ins import (
    StandInGpu,
    StandInTextures,
    a_scene_render_s_materials,
    drawn_by,
    ready_passes,
    values_of_the_draw,
)
from scene_render_stand_ins import ValueInput, a_scene_render
from tatolab.scene import _native, scene_render_opened_stage
from tatolab.scene.preview_surface_materialx import fed_by_pictures, shape_of
from tatolab.scene.scene_render_material_pictures import MOST_MATERIAL_PICTURES, MaterialPictures
from tatolab.scene.materialx_relief import generated_material_shader
from tatolab.scene.scene_state import SceneState
from test_materialx_shaders import PARQUET
from test_scene_render_cards import Frame, FramesArriving, the_room_with_cards
from test_scene_render_materialx import warnings

__all__ = ["warnings"]

SCREEN = "/World/Looks/Screen"


class PictureElement:
    def __init__(self, material: str, name: str, *frames: Frame) -> None:
        self.material, self.input, self.picture = material, name, FramesArriving(*frames)


def a_render_of(element: PictureElement, tmp_path: Path) -> "tuple[Any, Any, ValueInput]":
    pictures = ValueInput([element])
    each_frame, ctx, states, _, _ = a_scene_render(material_pictures=pictures)
    states.waiting.append(SceneState(str(the_room_with_cards(tmp_path))))
    return each_frame, ctx, pictures


def images_bound(ctx: Any) -> "list[Any]":
    return ctx.gpu_full_access.kernels[0].draws[-1]["bindings"]["images"]


@pytest.fixture
def warned(monkeypatch: pytest.MonkeyPatch) -> "list[str]":
    lines: "list[str]" = []
    monkeypatch.setattr(scene_render_module.log, "warning", lambda message, **attrs: lines.append(message))
    return lines


def test_a_wired_picture_is_copied_in_and_bound_after_the_drawings_images(tmp_path: Path, warned: "list[str]"):
    element = PictureElement(SCREEN, "emissiveColor", Frame("camera-0"), Frame("camera-1"))
    each_frame, ctx, pictures = a_render_of(element, tmp_path)

    each_frame(ctx)
    *_, live = images_bound(ctx)
    assert live.copied_from == "camera-0"
    (program,) = ctx.gpu_limited_access.frame_programs.values()
    declared = len(program.declarations)
    each_frame(ctx)
    assert images_bound(ctx)[-1] is live and live.copied_from == "camera-1"
    each_frame(ctx)
    assert images_bound(ctx)[-1] is live, "the last frame stays while none arrives"
    assert len(program.declarations) == declared, "a picture playing declares nothing"

    pictures.value = []
    each_frame(ctx)
    assert live not in images_bound(ctx) and live.closed


def test_a_picture_of_another_size_or_for_another_input_lets_go_of_the_frames_before(tmp_path: Path, warned: "list[str]"):
    each_frame, ctx, pictures = a_render_of(PictureElement(SCREEN, "emissiveColor", Frame("small", 8, 4)), tmp_path)
    each_frame(ctx)
    small = images_bound(ctx)[-1]

    pictures.value = [PictureElement(SCREEN, "emissiveColor", Frame("large", 16, 8))]
    each_frame(ctx)
    large = images_bound(ctx)[-1]
    assert small.closed and (large.width, large.copied_from) == (16, "large")

    pictures.value = [PictureElement(SCREEN, "roughness")]
    each_frame(ctx)
    assert large.closed and large not in images_bound(ctx)


TWO_SCREENS_USDA = """#usda 1.0

def Xform "World"
{
    def Scope "Looks"
    {
        def Material "Left"
        {
            token outputs:surface.connect = </World/Looks/Left/Surface.outputs:surface>
            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:emissiveColor = (1, 1, 1)
                token outputs:surface
            }
        }

        def Material "Right"
        {
            token outputs:surface.connect = </World/Looks/Right/Surface.outputs:surface>
            def Shader "Surface"
            {
                uniform token info:id = "UsdPreviewSurface"
                color3f inputs:emissiveColor = (1, 1, 1)
                token outputs:surface
            }
        }
    }

    def Mesh "LeftScreen" (prepend apiSchemas = ["MaterialBindingAPI"])
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(-2, 0, 0), (-1, 0, 0), (-2, 1, 0)]
        rel material:binding = </World/Looks/Left>
    }

    def Mesh "RightScreen" (prepend apiSchemas = ["MaterialBindingAPI"])
    {
        int[] faceVertexCounts = [3]
        int[] faceVertexIndices = [0, 1, 2]
        point3f[] points = [(1, 0, 0), (2, 0, 0), (1, 1, 0)]
        rel material:binding = </World/Looks/Right>
    }
}
"""


def test_a_material_a_picture_feeds_is_told_apart_from_one_like_it(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    told_apart: "list[list[str]]" = []
    alike: "list[int]" = []
    opened = _native.SceneStage

    class Stage:
        def __init__(self, *arguments: Any) -> None:
            self.stage = opened(*arguments)

        def __getattr__(self, name: str) -> Any:
            return getattr(self.stage, name)

        def drawing_textures(self, paths: "list[str]") -> Any:
            told_apart.append(paths)
            textures = self.stage.drawing_textures(paths)
            alike.append(sum(row["path"].startswith("/World/Looks") for row in textures.preview_surface_materials))
            return textures

    monkeypatch.setattr(scene_render_opened_stage._native, "SceneStage", Stage)
    screens = tmp_path / "screens.usda"
    screens.write_text(TWO_SCREENS_USDA)
    pictures = ValueInput([])
    each_frame, ctx, states, _, _ = a_scene_render(material_pictures=pictures)
    states.waiting.append(SceneState(str(screens)))
    each_frame(ctx)
    each_frame(ctx)

    assert (told_apart, alike) == ([[]], [1]), "two materials alike are drawn as one"

    pictures.value = [PictureElement("/World/Looks/Right", "emissiveColor", Frame("picture-1"))]
    each_frame(ctx)
    each_frame(ctx)

    assert (told_apart[1:], alike[1:]) == ([["/World/Looks/Right"]], [2]), "a picture shows on its own material alone"


def test_unwiring_a_picture_or_wiring_another_lets_go_of_the_frames_before(tmp_path: Path, warned: "list[str]"):
    element = PictureElement(SCREEN, "emissiveColor", Frame("camera-0"))
    each_frame, ctx, _ = a_render_of(element, tmp_path)
    each_frame(ctx)
    live = images_bound(ctx)[-1]

    element.picture.links = ["player.video"]
    each_frame(ctx)
    assert live.closed and live not in images_bound(ctx), "none of the new source's frames arrived"

    element.picture.waiting.append(Frame("player-0"))
    each_frame(ctx)
    (played,) = [image for image in images_bound(ctx) if getattr(image, "copied_from", None) == "player-0"]
    element.picture.links = []
    each_frame(ctx)
    assert played.closed and played not in images_bound(ctx)


class TexturesHandedOut:
    def __init__(self) -> None:
        self.textures: "list[Any]" = []

    def acquire_texture(self, width: int, height: int, *_: Any, **__: Any) -> Any:
        texture = SimpleNamespace(width=width, height=height, closed=False)
        texture.close = lambda: setattr(texture, "closed", True)
        self.textures.append(texture)
        return texture


def test_the_picture_drawn_stays_until_a_frame_of_another_size_is_copied_in():
    landed, gpu = MaterialPictures(), TexturesHandedOut()
    element = PictureElement(SCREEN, "emissiveColor", Frame("small", 8, 4), Frame("large", 16, 8))
    landed.land(gpu, [element])
    landed.landed(lambda imported: "small")
    landed.land(gpu, [element])
    small, large = gpu.textures

    landed.undo_this_landing(name_again=False)
    assert large.closed and not small.closed and landed.bound_after([])[0] == [small], "its copy failed"

    element.picture.waiting.append(Frame("large", 16, 8))
    landed.land(gpu, [element])
    assert not small.closed
    landed.landed(lambda imported: "large")
    assert small.closed and landed.bound_after([])[0] == [gpu.textures[-1]]


def test_a_frame_of_a_tick_the_budget_drops_is_named_again_and_one_past_the_most_is_refused():
    landed = MaterialPictures()

    class Gpu:
        def acquire_texture(self, width: int, height: int, *_: Any, **__: Any) -> Any:
            return type("Texture", (), {"width": width, "height": height, "close": lambda self: None})()

    element = PictureElement(SCREEN, "emissiveColor", Frame("camera-0"))
    assert landed.land(Gpu(), [element]) == []
    assert landed.bound_after(["file"])[1] == {(SCREEN, "emissiveColor"): 1}
    landed.undo_this_landing()
    assert landed.bound_after(["file"]) == (["file"], {}), "its copy never ran"

    assert landed.materials_shown_anew() == set()

    landed.land(Gpu(), [element])
    assert list(landed.landing().imported.values()) == ["camera-0"]
    assert landed.materials_shown_anew() == {SCREEN}
    landed.landed(lambda imported: "camera-0")
    landed.land(Gpu(), [element])
    assert landed.materials_shown_anew() == set(), "it goes on showing the frame before"
    assert landed.landing().imported == {} and landed.bound_after(["file"])[1] == {(SCREEN, "emissiveColor"): 1}

    many = [PictureElement(SCREEN, f"image_{number}:file") for number in range(MOST_MATERIAL_PICTURES + 1)]
    (warning,) = landed.land(Gpu(), many)
    assert f"first {MOST_MATERIAL_PICTURES}" in warning


def test_a_documents_image_input_reads_the_picture_in_the_shader_already_built(tmp_path: Path, warnings: "list[str]"):
    document = tmp_path / "parquet.mtlx"
    document.write_text(PARQUET)
    gpu, textures = StandInGpu(), StandInTextures(document)
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)
    members = {member.name: member for member in generated_material_shader(document).uniforms.members}

    def images_read() -> "list[int]":
        (drawn,) = drawn_by(materials, gpu, textures)
        values = values_of_the_draw(drawn)
        # After how many surfaces' values the draw holds, in a register of its own.
        return [
            struct.unpack_from("<i", values, 16 + members[f"parquet_{name}_file_image"].offset)[0]
            for name in ("color", "normal")
        ]

    assert images_read() == [2, 5], "the file's own images"
    materials.pictures = {("/World/Looks/Parquet", "parquet_color:file"): 9}
    assert images_read() == [9, 5]
    assert materials.numbers_of(textures, {"/World/Looks/Parquet"}) == [textures.materialx_materials[0]["index"]]
    assert materials.numbers_of(textures, {"/World/Looks/Another"}) == []
    materials.pictures = {}
    assert images_read() == [2, 5]
    assert len(gpu.requests) == 1, "wiring a picture asks for no other kernel"

    materials.pictures = {("/World/Looks/Parquet", "parquet_surface:metalness"): 9}
    assert images_read() == images_read() == [2, 5]
    assert len(warnings) == 1 and "no such image" in warnings[0]


def a_surface(**inputs: Any) -> "dict[str, Any]":
    return {"path": SCREEN, "model": "UsdPreviewSurface", "glass": False, "inputs": inputs}


def test_a_preview_surfaces_input_is_fed_by_the_picture_as_its_texture_or_as_its_kind_reads_one():
    textured = {"image": 1, "channel": "rgb", "scale": [2.0] * 4, "bias": [0.0] * 4, "srgb": True, "wrap": ("clamp", "clamp")}
    surface = a_surface(diffuseColor=textured, emissiveColor=[0.1, 0.2, 0.3], roughness=[0.5])
    refused: "list[str]" = []

    fed = fed_by_pictures(
        surface,
        {(SCREEN, "diffuseColor"): 7, (SCREEN, "emissiveColor"): 8, (SCREEN, "roughness"): 9, ("/Other", "roughness"): 6},
        refused.append,
    )

    assert fed["inputs"]["diffuseColor"] == {**textured, "image": 7}, "read as the file's image is"
    assert (fed["inputs"]["emissiveColor"]["channel"], fed["inputs"]["emissiveColor"]["srgb"]) == ("rgb", True)
    assert (fed["inputs"]["roughness"]["channel"], fed["inputs"]["roughness"]["srgb"]) == ("r", False)
    assert [texture.name for texture in shape_of(fed).textures] == ["diffuseColor", "emissiveColor", "roughness"]
    assert surface["inputs"]["emissiveColor"] == [0.1, 0.2, 0.3] and refused == []


def test_a_gltf_material_is_fed_by_the_name_its_contents_show_and_a_mesh_layout_input_is_refused():
    surface = {**a_surface(emissive=[0.0, 0.0, 0.0], alpha=[1.0]), "model": "gltf_pbr"}
    refused: "list[str]" = []

    fed = fed_by_pictures(surface, {(SCREEN, "emissiveColor"): 3, (SCREEN, "opacity"): 4}, refused.append)

    assert fed["inputs"]["emissive"]["image"] == 3 and fed["inputs"]["alpha"] == [1.0]
    assert len(refused) == 1 and "'opacity'" in refused[0]


def test_the_opacity_of_a_gltf_material_that_lets_light_through_feeds_what_it_transmits():
    held = {"image": 1, "channel": "r", "scale": [-1.0] * 4, "bias": [1.0] * 4}
    surface = {**a_surface(alpha=[1.0], transmission=held), "model": "gltf_pbr", "glass": True}

    fed = fed_by_pictures(surface, {(SCREEN, "opacity"): 4}, pytest.fail)

    assert fed["inputs"]["transmission"] == {**held, "image": 4} and fed["inputs"]["alpha"] == [1.0]
    even = {**surface, "inputs": {"alpha": held, "transmission": [0.5]}}
    refused: "list[str]" = []
    assert fed_by_pictures(even, {(SCREEN, "opacity"): 4}, refused.append) is even and len(refused) == 1, (
        "its coverage is not what it transmits"
    )
