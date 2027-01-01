# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Scene Render draws a MaterialX document's material through the shader MaterialX writes once its
kernel, asked for off the frame, is ready, over the color pass at its depth. Until then, and for good
where its shader cannot be generated or built, which is named once in the log, it is drawn matte."""

from __future__ import annotations

import re
import shutil
import subprocess
from pathlib import Path

import pytest

import tatolab.scene.scene_render_materialx as materialx_module
from materialx_stand_ins import (
    DRAW_ARGUMENTS,
    StandInGpu,
    StandInTextures,
    a_scene_render_s_materials,
    draws_solid_parts,
    corners_drawn,
    drawn_by,
    is_matte,
    passes_until,
    ready_passes,
)
from tatolab.scene import _native
from tatolab.scene.scene_render_color_pass_outputs import COLOR_PASS_OUTPUT_FORMATS
from tatolab.scene.scene_render_frame_passes import HDR_COLOR_FORMAT
from tatolab.scene.scene_render_frame_program import PerFrame, PerFrameAt
from tatolab.scene.scene_render_instances import CopiesOfAnObject
from tatolab.scene.scene_render_targets import COLOR_BLEND
from test_materialx_shaders import PARQUET, the_parquet


@pytest.fixture
def warnings(monkeypatch: pytest.MonkeyPatch) -> "list[str]":
    lines: "list[str]" = []
    monkeypatch.setattr(materialx_module.log, "warning", lambda message, **attrs: lines.append(message))
    return lines


def test_a_material_is_drawn_matte_until_its_materialx_kernel_is_ready_over_the_color_pass(
    tmp_path: Path, warnings: "list[str]"
):
    gpu, textures = StandInGpu(), StandInTextures(the_parquet(tmp_path))
    materials = a_scene_render_s_materials(gpu)

    (waiting,) = passes_until(materials, gpu, textures, lambda drawn: bool(gpu.requests))
    (request,) = gpu.requests
    assert request.arguments["depth_test"] == "greater_or_equal" and request.arguments["depth_write"] is False
    assert set(request.arguments["samplers"]) == {
        "images", "clamped_images", "environment_specular", "dome_suns_specular", "shadow_atlas"
    }, "only what its stages read"
    read = "#define parquet_color_file images[NonUniformResourceIndex(parquet_color_file_image)]"
    assert read in request.arguments["fragment_source"], "by the material of the fragment"
    assert waiting.kernel.label == "scene-render-matte", "its meshes are drawn matte while its kernel builds"
    request.state = "ready"
    (drawn,) = drawn_by(materials, gpu, textures)

    assert drawn.kernel is request.built
    assert (waiting.name, drawn.name) == ("material: Parquet", "material: Parquet"), "by the name the scene gives it"
    assert waiting.draws == drawn.draws == ("/World/Looks/Parquet",), "and a recording is told it"
    arguments = drawn.arguments
    assert (arguments["first_index"], arguments["index_count"]) == (0, 12), "one draw of its meshes alone"
    assert arguments["index_buffer"].indices(0, 12) == (*range(6), *range(12, 18))
    assert "discard;" not in request.arguments["fragment_source"].split("float4 main(")[1].split("discard_what")[0]
    assert arguments["keep"] == ["hdr", "depth"] and arguments["color_targets"] == ["hdr"]
    assert set(arguments["bindings"]) == {
        "records",
        "images",
        "clamped_images",
        "environment_specular",
        "environment_irradiance",
        "shadow_views",
        "shadow_atlas",
        "card_shadow_atlas",
        "ambient_occlusion",
        "pixelCB",
    }, "the scene's shadows beside its environment, and only what the kernel reads"
    assert isinstance(arguments["bindings"]["pixelCB"], (PerFrame, PerFrameAt))
    assert set(waiting.arguments["bindings"]) == set(arguments["bindings"]) - {"pixelCB"}, "matte, lit by the same"
    assert waiting.arguments["index_count"] == 12
    assert len(gpu.requests) == 1, "its kernel is asked for once"
    assert warnings == []


def test_a_material_whose_kernel_is_refused_stays_matte_and_is_named_once(tmp_path: Path, warnings: "list[str]"):
    gpu, textures = StandInGpu(), StandInTextures(the_parquet(tmp_path))
    materials = a_scene_render_s_materials(gpu)
    passes_until(materials, gpu, textures, lambda drawn: bool(gpu.requests))
    gpu.requests[0].state, gpu.requests[0].refusal = "refused", "no entry point `main`"

    for _ in range(3):
        assert [is_matte(each) for each in drawn_by(materials, gpu, textures)] == [True]
    assert warnings == ["Scene Render draws the MaterialX material parquet of parquet.mtlx matte: no entry point `main`"]


def test_a_document_that_does_not_read_stays_matte_and_is_named_once(tmp_path: Path, warnings: "list[str]"):
    document = tmp_path / "broken.mtlx"
    document.write_text("<materialx")
    gpu, textures = StandInGpu(), StandInTextures(document)
    materials = a_scene_render_s_materials(gpu)

    passes_until(materials, gpu, textures, lambda drawn: bool(warnings))
    assert [is_matte(each) for each in drawn_by(materials, gpu, textures)] == [True]
    assert len(warnings) == 1 and "broken.mtlx" in warnings[0]
    assert gpu.requests == []


def test_a_material_reading_an_image_past_those_the_shaders_read_stays_matte_and_is_named_once(
    tmp_path: Path, warnings: "list[str]"
):
    most = _native.DrawingTextures.MOST_IMAGES
    images = [("./parquet_diff.jpg", 2), ("./parquet_nor_gl.jpg", most)]
    gpu, textures = StandInGpu(), StandInTextures(the_parquet(tmp_path), images=images)
    materials = a_scene_render_s_materials(gpu)
    passes_until(materials, gpu, textures, lambda drawn: bool(gpu.requests))
    gpu.build_all()

    for _ in range(2):
        assert [is_matte(each) for each in drawn_by(materials, gpu, textures)] == [True]
    assert warnings == [
        f"Scene Render draws the MaterialX material /World/Looks/Parquet matte: it reads an image past the first {most}"
    ]


def test_a_document_s_see_through_meshes_are_laid_over_what_is_behind_them_by_a_kernel_of_their_own(tmp_path: Path):
    document = tmp_path / "pane.mtlx"
    document.write_text(PARQUET.replace('type="surfaceshader">', 'type="surfaceshader">\n    <input name="opacity" type="color3" value="0.5, 0.5, 0.5" />', 1))
    panes = [(18, 3, (0.0, 0.0, 1.0)), (21, 3, (0.0, 0.0, -1.0))]
    gpu, textures = StandInGpu(), StandInTextures(document, see_through=panes)
    materials = a_scene_render_s_materials(gpu)

    opaque, over = ready_passes(materials, gpu, textures)

    opaque_request, see_through_request = sorted(gpu.requests, key=lambda request: "color_blend" in request.arguments)
    assert (opaque.kernel, over.kernel) == (opaque_request.built, see_through_request.built)
    assert see_through_request.arguments["color_blend"] == COLOR_BLEND
    assert "color_blend" not in opaque_request.arguments
    assert over.arguments["index_buffer"].indices(*corners_drawn(over)) == (21, 22, 23, 18, 19, 20), "the farthest first"
    assert over.arguments["color_targets"] == ["hdr", "shown", "video"], "it hides a card's video as it hides light"
    _spirv_of(see_through_request.arguments["fragment_source"], tmp_path)


def test_the_solid_parts_of_cut_out_meshes_hide_what_is_behind_them_ahead_of_their_light(tmp_path: Path):
    # Laid over each other in the order one mesh holds them, a tree's far leaves showed over its near ones.
    document = tmp_path / "leaves.mtlx"
    document.write_text(PARQUET.replace('type="surfaceshader">', 'type="surfaceshader">\n    <input name="opacity" type="color3" value="0.5, 0.5, 0.5" />', 1))
    leaves = [(18, 3, (0.0, 0.0, 1.0)), (21, 3, (0.0, 0.0, -1.0))]
    gpu = StandInGpu()
    textures = StandInTextures(document, see_through=leaves, copied=[(0, 30, 3, True)])
    materials = a_scene_render_s_materials(gpu)
    copies = {0: CopiesOfAnObject(5, 1)}
    ready_passes(materials, gpu, textures, copies=copies)

    opaque, of_the_copies, of_the_scene, *lights = drawn_by(materials, gpu, textures, copies=copies)

    assert [draws_solid_parts(each) for each in (opaque, of_the_copies, of_the_scene, *lights)] == [False, True, True, False, False]
    (kernel,) = [arguments for arguments in gpu.matte if arguments["label"] == "scene-render-cut-outs"]
    assert (kernel["depth_write"], kernel["depth_test"]) == (True, "greater_or_equal")
    for solid, light in zip((of_the_copies, of_the_scene), lights):
        drawn, shaded = solid.arguments, light.arguments
        assert drawn["keep"] == ["hdr", "depth"] and drawn["color_targets"] == ["hdr"], "the light behind stays"
        same = ("index_buffer", "push_constants", "depth_target")
        assert [drawn[name] for name in same] == [shaded[name] for name in same]
        assert corners_drawn(solid) == corners_drawn(light)
    assert of_the_copies.arguments["draw_counts"] is lights[0].arguments["draw_counts"], "as many copies"
    _spirv_of(kernel["fragment_source"], tmp_path)


def test_an_object_s_copies_are_drawn_as_many_times_as_there_are_of_them_without_another_plan(tmp_path: Path):
    copied = [(0, 30, 3, False)]
    gpu, textures = StandInGpu(), StandInTextures(the_parquet(tmp_path), opaque=[(0, 6)], copied=copied)
    materials = a_scene_render_s_materials(gpu)

    of_the_scene, of_the_copies = ready_passes(materials, gpu, textures, copies={0: CopiesOfAnObject(5, 1)})

    assert "draw_counts" not in of_the_scene.arguments
    drawn = of_the_copies.arguments
    assert drawn["draw_counts"].counts == {"instance_count": 5, "first_instance": 1}
    assert drawn["index_buffer"].indices(drawn["first_index"], drawn["index_count"]) == (30, 31, 32)
    assert of_the_copies.kernel is of_the_scene.kernel and len(gpu.requests) == 1
    _, more = drawn_by(materials, gpu, textures, copies={0: CopiesOfAnObject(9, 2)})
    assert more.arguments["draw_counts"].counts == {"instance_count": 9, "first_instance": 2}


def _spirv_of(fragment: str, tmp_path: Path) -> "str | None":
    """`fragment` as slangc compiles it to SPIR-V assembly, or `None` where there is no slangc."""
    slangc = shutil.which("slangc")
    if slangc is None:
        return None
    (tmp_path / "fragment.slang").write_text(fragment)
    compiled = subprocess.run(
        [slangc, "fragment.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv-asm"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert compiled.returncode == 0, compiled.stderr
    return compiled.stdout


def test_a_see_through_surface_waiting_for_its_kernel_hides_a_card_s_video_as_it_hides_light(tmp_path: Path):
    gpu = StandInGpu()
    a_scene_render_s_materials(gpu)

    opaque, see_through, _ = gpu.matte
    assert opaque["color_attachment_formats"] == [HDR_COLOR_FORMAT]
    assert see_through["color_attachment_formats"] == COLOR_PASS_OUTPUT_FORMATS
    _spirv_of(see_through["fragment_source"], tmp_path)


def a_document_of(tmp_path: Path, nodes: str) -> Path:
    document = tmp_path / "parquet.mtlx"
    document.write_text(
        f"""<?xml version="1.0"?>
<materialx version="1.39">
  {nodes}
  <surfacematerial name="parquet" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="surface" />
  </surfacematerial>
</materialx>
"""
    )
    return document


def a_surface_of(kind: str, name: str) -> str:
    return (
        f'<{name} name="of" type="{kind.upper()}" />'
        f'<surface name="surface" type="surfaceshader"><input name="{kind}" type="{kind.upper()}" nodename="of" /></surface>'
    )


@pytest.mark.parametrize(
    "nodes, read",
    [
        (a_surface_of("bsdf", "oren_nayar_diffuse_bsdf"), {"shadow_atlas"}),
        (a_surface_of("bsdf", "conductor_bsdf"), {"environment_specular", "dome_suns_specular", "shadow_atlas"}),
        (a_surface_of("edf", "uniform_edf"), set()),
        ('<surface_unlit name="surface" type="surfaceshader" />', set()),
    ],
    ids=["diffuse", "metal", "glowing", "unlit"],
)
def test_a_kernel_chooses_samplers_only_for_what_its_own_shader_reads(
    tmp_path: Path, warnings: "list[str]", nodes: str, read: "set[str]"
):
    """The engine refuses one for a binding the compiled shader does not declare."""
    gpu, textures = StandInGpu(), StandInTextures(a_document_of(tmp_path, nodes))

    passes_until(a_scene_render_s_materials(gpu), gpu, textures, lambda drawn: bool(gpu.requests or warnings))

    assert warnings == []
    (request,) = gpu.requests
    assert set(request.arguments["samplers"]) == read | {"images", "clamped_images"}
    lit = "area_lights_reach(" in request.arguments["fragment_source"]
    assert ('printf("tells ' in request.arguments["fragment_source"]) == lit, "only a lit surface counts its lights"
    spirv = _spirv_of(request.arguments["fragment_source"], tmp_path)
    if spirv is None:
        return
    declared = set(re.findall(r"OpDecorate %(\w+) Binding", spirv))
    assert declared & {"environment_specular", "dome_suns_specular", "shadow_atlas"} == read


def test_a_draw_binds_only_the_images_its_surfaces_and_the_lights_read(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    # Bound whole, the hundreds of images of a large scene took each draw over a millisecond.
    images = [f"image {index}" for index in range(448)]
    monkeypatch.setitem(DRAW_ARGUMENTS, "bindings", {**DRAW_ARGUMENTS["bindings"], "images": images})
    gpu, textures = StandInGpu(), StandInTextures(the_parquet(tmp_path))
    textures.images_read = ([[1], [], [], [5, 7]], [9, 600])

    (drawn,) = ready_passes(a_scene_render_s_materials(gpu), gpu, textures)

    # The first is what the engine reads for any left out; its record names one more than its
    # document does, and an image past those a draw binds is left out.
    read = {index: f"image {index}" for index in (0, 2, 5, 7, 9)}
    assert drawn.arguments["bindings"]["images"] == drawn.arguments["bindings"]["clamped_images"] == read
