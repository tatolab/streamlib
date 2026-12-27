# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Glass shows its own far side through itself: the far sides of a scene's glass are drawn ahead of it
into a picture of their own, which the near side reads where its light leaves."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

import pytest
from materialx_stand_ins import StandInGpu, a_scene_render_s_materials, corners_drawn, drawn_by, draws_far_sides, ready_passes
from tatolab.scene import _native
from tatolab.scene.scene_render_far_sides import FAR_SIDES_LIGHT, is_a_tinted_shell, may_hold_light_back
from tatolab.scene.scene_render_frame_program import ExtentOf
from tatolab.scene.scene_render_glass import FAR_SIDES_BINDING
from test_preview_surfaces_through_materialx import SURFACES_USDA


def the_glass(tmp_path: Path) -> "_native.SceneStage":
    """A scene holding opaque surfaces and one pane of glass seen from both sides."""
    scene = tmp_path / "surfaces.usda"
    scene.write_text(SURFACES_USDA.replace("doubleSided = 0", "doubleSided = 1"))
    (tmp_path / "scratch").mkdir()
    return _native.SceneStage(scene, "", tmp_path / "scratch")


def the_far_sides(tmp_path: Path):
    """The passes drawing the far sides and the glass of a scene holding one pane, and its corners."""
    textures = the_glass(tmp_path).drawing_textures()
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)
    passes = drawn_by(materials, gpu, textures)
    (glass,) = [each for each in passes if FAR_SIDES_BINDING in each.arguments["bindings"]]
    far_sides = [each for each in passes if draws_far_sides(each)]
    return textures, passes, far_sides, glass


def test_the_far_sides_are_drawn_half_as_large_ahead_of_the_glass_that_reads_them(tmp_path: Path):
    _textures, passes, (far_sides,), glass = the_far_sides(tmp_path)

    assert passes.index(far_sides) < passes.index(glass)
    assert glass.arguments["bindings"][FAR_SIDES_BINDING] is far_sides.arguments["color_targets"][0]
    assert far_sides.arguments["color_targets"][0].name == FAR_SIDES_LIGHT
    assert far_sides.arguments["extent"] == ExtentOf(1)
    assert "depth_target" not in far_sides.arguments and "keep" not in far_sides.arguments, "each frame begins with none"


def test_only_the_faces_turned_away_are_drawn(tmp_path: Path):
    textures, _passes, (far_sides,), _glass = the_far_sides(tmp_path)
    ((first_corner, count, _middle),) = textures.see_through

    first, drawn = corners_drawn(far_sides)

    corners = far_sides.arguments["index_buffer"].indices(first, drawn)
    assert corners == tuple(range(first_corner, first_corner + count // 2))


def test_the_editor_view_s_glass_shows_no_far_side(tmp_path: Path):
    textures = the_glass(tmp_path).drawing_textures()
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)
    materials.in_the_picture = materials.in_the_editor_view

    passes = drawn_by(materials, gpu, textures)

    assert not any(map(draws_far_sides, passes))
    (glass,) = [each for each in passes if FAR_SIDES_BINDING in each.arguments["bindings"]]
    assert glass.arguments["bindings"][FAR_SIDES_BINDING].size == (1, 1)


@pytest.mark.parametrize(
    "opacity, metallic, held_back",
    [(0.0, [0.0], False), (0.25, [0.0], True), (None, [0.0], True), (0.0, [0.5], True), (0.0, {"image": 1}, True)],
)
def test_only_glass_that_somewhere_holds_light_back_has_a_far_side_to_show(opacity, metallic, held_back: bool):
    assert may_hold_light_back({"opacity": opacity, "inputs": {"metallic": metallic}}) == held_back


@pytest.mark.parametrize(
    "model, color, thickness, tinted",
    [
        ("gltf_pbr", [1.0, 0.2, 0.2], 0.0, True),
        ("gltf_pbr", {"image": 0}, 0.0, True),
        ("gltf_pbr", [1.0, 1.0, 1.0], 0.0, False),
        ("gltf_pbr", [1.0, 0.2, 0.2], 0.4, False),
        ("UsdPreviewSurface", [1.0, 0.2, 0.2], 0.0, False),
    ],
)
def test_a_colored_shell_of_a_gltf_file_s_glass_tints_light_at_its_far_side_too(model, color, thickness, tinted: bool):
    name = "base_color" if model == "gltf_pbr" else "diffuseColor"
    assert is_a_tinted_shell({"model": model, "inputs": {name: color, "thickness": [thickness]}}) == tinted


def test_the_fragment_stage_drawing_them_compiles(tmp_path: Path):
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    materials.surfaces.far_sides.ready(gpu)
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    (tmp_path / "far.slang").write_text(gpu.far_sides.arguments["fragment_source"])

    run = subprocess.run(
        [slangc, "far.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "far.spv"],
        cwd=tmp_path, capture_output=True, text=True,
    )

    assert run.returncode == 0, run.stderr
