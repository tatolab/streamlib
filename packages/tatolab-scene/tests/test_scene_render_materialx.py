# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render draws a MaterialX material through the shader MaterialX writes once its kernel,
asked for off the frame, is ready, over the color pass at its depth; a material whose shader
cannot be generated or built keeps the color pass's shading and is named once in the log."""

from __future__ import annotations

import time
from pathlib import Path
from typing import Any

import pytest

import tatolab.scene.scene_render_materialx as materialx_module
from tatolab.scene.scene_render_frame_passes import DEPTH_ATTACHMENT, HDR_COLOR
from tatolab.scene.scene_render_materialx import MaterialXMaterials
from test_materialx_shaders import PARQUET


class StandInKernel:
    binding_names = [
        "records",
        "images",
        "environment_specular",
        "environment_irradiance",
        "shadow_views",
        "shadow_atlas",
        "card_shadow_atlas",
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


class StandInGpu:
    def __init__(self) -> None:
        self.requests: "list[StandInRequest]" = []

    def request_graphics_kernel(self, **arguments: Any) -> StandInRequest:
        self.requests.append(StandInRequest(arguments))
        return self.requests[-1]


class StandInTextures:
    def __init__(self, document: Path, radiance: "tuple[float, float, float] | None" = (1.0, 1.0, 1.0)) -> None:
        self.materialx_materials = [
            (3, "/World/Looks/Parquet", str(document), "parquet", [("./parquet_diff.jpg", 2), ("./parquet_nor_gl.jpg", 5)], [(0, 6), (12, 6)], [])
        ]
        self.environment_radiance = radiance


DRAW_ARGUMENTS = {
    "bindings": {"records": "records-texture", "images": ["image"], "deformations": "deformations-texture"},
    "vertex_buffers": ["vertices"],
    "index_buffer": "indices",
    "index_type": "uint32",
    "index_count": 18,
}
TARGETS = {HDR_COLOR: "hdr", DEPTH_ATTACHMENT: "depth"}
LIT_BY = {
    "environment_specular": "specular-cube",
    "environment_irradiance": "irradiance-cube",
    "shadow_views": "views",
    "shadow_atlas": "atlas",
    "card_shadow_atlas": "card-atlas",
    "area_light_table": "table",
}


#: The view a frame is drawn through, as `DrawingTextures.view` hands it back.
VIEW = ((), (1.0, 2.0, 3.0), (0.0, 0.0, -1.0), 0.1, 100.0, False)


def drawn_by(materials: MaterialXMaterials, *arguments: Any) -> "list[Any]":
    """Every pass `materials` draws a frame with, before and after the color pass's second part."""
    under, over = materials.passes(*arguments, lambda indices, with_the_copies: [])
    return under + over


@pytest.fixture
def warnings(monkeypatch: pytest.MonkeyPatch) -> "list[str]":
    lines: "list[str]" = []
    monkeypatch.setattr(materialx_module.log, "warning", lambda message, **attrs: lines.append(message))
    monkeypatch.setattr(materialx_module.log, "info", lambda message, **attrs: None)
    return lines


def passes_until(materials: MaterialXMaterials, gpu: StandInGpu, textures: Any, done: Any) -> "list[Any]":
    deadline = time.monotonic() + 10.0
    while True:
        drawn = drawn_by(materials, gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW)
        if done(drawn):
            return drawn
        assert time.monotonic() < deadline, "the material never reached what the test waits for"
        time.sleep(0.01)


def a_scene_render_s_materials() -> MaterialXMaterials:
    return MaterialXMaterials(
        {"vertex_source": "vertex", "push_constant_size": 4, "vertex_input": [], "depth_test": "less", "cull_mode": "none", "samplers": {"images": {"filter": "linear"}, "clamped_images": {}}}
    )


def test_a_material_is_drawn_through_its_materialx_kernel_once_ready_over_the_color_pass(tmp_path: Path, warnings: "list[str]"):
    document = tmp_path / "parquet.mtlx"
    document.write_text(PARQUET)
    gpu, textures, materials = StandInGpu(), StandInTextures(document), a_scene_render_s_materials()

    passes_until(materials, gpu, textures, lambda drawn: bool(gpu.requests))
    request = gpu.requests[0]
    assert request.arguments["depth_test"] == "less_or_equal" and request.arguments["depth_write"] is False
    assert set(request.arguments["samplers"]) == {"images", "clamped_images", "environment_specular", "dome_suns_specular", "shadow_atlas"}, "only what its stages read"
    assert "#define parquet_color_file images[parquet_color_file_image]" in request.arguments["fragment_source"]
    assert drawn_by(materials, gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW) == [], (
        "nothing is drawn through it while its kernel builds"
    )
    request.state = "ready"
    drawn = passes_until(materials, gpu, textures, bool)

    assert [(each.arguments["first_vertex"], each.arguments["vertex_count"]) for each in drawn] == [(0, 18)], (
        "one draw over the span of its meshes, as a kernel is drawn once a batch"
    )
    assert "if (material_of(fragment) != 3) discard;" in request.arguments["fragment_source"]
    arguments = drawn[0].arguments
    assert "index_buffer" not in arguments, "its meshes' corners are drawn in their own order"
    assert arguments["keep"] == ["hdr", "depth"] and arguments["color_targets"] == ["hdr"]
    assert set(arguments["bindings"]) == {
        "records",
        "images",
        "environment_specular",
        "environment_irradiance",
        "shadow_views",
        "shadow_atlas",
        "card_shadow_atlas",
        "pixelCB",
    }, "the color pass's shadows beside its environment, and only what the kernel reads"
    assert isinstance(arguments["bindings"]["pixelCB"], bytes)
    assert len(gpu.requests) == 1, "its kernel is asked for once"
    assert warnings == []


def test_a_material_whose_kernel_is_refused_keeps_the_color_pass_s_shading_and_is_named_once(tmp_path: Path, warnings: "list[str]"):
    document = tmp_path / "parquet.mtlx"
    document.write_text(PARQUET)
    gpu, textures, materials = StandInGpu(), StandInTextures(document), a_scene_render_s_materials()
    passes_until(materials, gpu, textures, lambda drawn: bool(gpu.requests))
    gpu.requests[0].state, gpu.requests[0].refusal = "refused", "no entry point `main`"

    for _ in range(3):
        assert drawn_by(materials, gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW) == []
    assert len(warnings) == 1 and "/World/Looks/Parquet" in warnings[0] and "no entry point `main`" in warnings[0]


def test_a_document_that_does_not_read_keeps_the_color_pass_s_shading_and_is_named_once(tmp_path: Path, warnings: "list[str]"):
    document = tmp_path / "broken.mtlx"
    document.write_text("<materialx")
    gpu, textures, materials = StandInGpu(), StandInTextures(document), a_scene_render_s_materials()

    passes_until(materials, gpu, textures, lambda drawn: bool(warnings))
    drawn_by(materials, gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW)
    assert len(warnings) == 1 and "/World/Looks/Parquet" in warnings[0] and "broken.mtlx" in warnings[0]
    assert gpu.requests == []


def test_without_a_dome_image_the_materials_keep_the_color_pass_s_shading(tmp_path: Path, warnings: "list[str]"):
    document = tmp_path / "parquet.mtlx"
    document.write_text(PARQUET)
    gpu, materials = StandInGpu(), a_scene_render_s_materials()
    textures = StandInTextures(document, radiance=None)
    assert drawn_by(materials, gpu, textures, DRAW_ARGUMENTS, TARGETS, (64, 32), b"constants", LIT_BY, VIEW) == []
    assert gpu.requests == [] and len(warnings) == 1 and "dome light's image" in warnings[0]
