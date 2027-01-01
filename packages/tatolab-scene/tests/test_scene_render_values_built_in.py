# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A MaterialX document's material draws with its values built into its shader once they have
rested, and through the shader that reads them from the first other value on."""

from __future__ import annotations

import re
import shutil
import subprocess
from pathlib import Path

import pytest
from materialx_stand_ins import StandInGpu, StandInTextures, a_scene_render_s_materials, drawn_by, ready_passes

from tatolab.scene import _native, scene_render_values_built_in
from tatolab.scene.materialx_inputs import members_given
from tatolab.scene.materialx_shaders import PIXEL_UNIFORM_BUFFER
from tatolab.scene.scene_render_materialx import BINDINGS
from tatolab.scene.scene_render_surface_shaders import MaterialXDocument, SurfaceKind, generated_shader, surface_fragment
from tatolab.scene.scene_render_lights_at_hand import MOST_LIGHTS_AT_HAND
from tatolab.scene.scene_render_values_built_in import A_FACES_SHADOW_IS_IN_THE_ATLAS, reading_none_of, what_it_is_without, with_values_built_in
from test_scene_materialx_inputs import PARQUET, logged

__all__ = ["logged"]

IMAGES = [("parquet_diff.png", 2)]


@pytest.fixture
def document(tmp_path: Path) -> Path:
    written = tmp_path / "parquet.mtlx"
    written.write_text(PARQUET)
    return written


@pytest.fixture
def rests(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(scene_render_values_built_in, "RESTED_AFTER_SECONDS", 0.0)


def draws_with_its_values_built_in(drawn) -> bool:
    return drawn.kernel.label.endswith("with the values of /World/Looks/Parquet")


def test_a_material_at_rest_draws_with_its_values_built_in_until_another_value(document: Path, rests, logged):
    gpu, textures = StandInGpu(), StandInTextures(document, images=IMAGES)
    materials = a_scene_render_s_materials(gpu)
    (reading,) = ready_passes(materials, gpu, textures)
    drawn_by(materials, gpu, textures)
    (waiting,) = drawn_by(materials, gpu, textures)
    assert len(gpu.requests) == 2 and waiting.kernel is reading.kernel, "it draws as before while the kernel is built"

    said = "with the values of /World/Looks/Parquet built in from this frame on"
    assert not any(said in line for line in logged)
    gpu.build_all()
    (built_in,) = drawn_by(materials, gpu, textures)
    drawn_by(materials, gpu, textures)
    assert sum(said in line for line in logged) == 1, "it says so once, as it first does"
    given = [("surface:metalness", [0.875])]
    (edited,) = drawn_by(materials, gpu, StandInTextures(document, images=IMAGES, given=given))

    assert draws_with_its_values_built_in(built_in)
    assert edited.kernel is reading.kernel, "another value draws in the same frame"
    (moved_since,) = drawn_by(materials, gpu, StandInTextures(document, images=IMAGES, given=given))
    assert "surface_metalness_built_in = 0.875;" in gpu.requests[-1].arguments["fragment_source"]
    gpu.build_all()
    (at_rest,) = drawn_by(materials, gpu, StandInTextures(document, images=IMAGES, given=given))
    assert not draws_with_its_values_built_in(moved_since) and draws_with_its_values_built_in(at_rest)


def test_a_kernel_ready_as_its_material_takes_another_value_is_not_said_to_draw(document: Path, rests, logged):
    gpu, textures = StandInGpu(), StandInTextures(document, images=IMAGES)
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)
    drawn_by(materials, gpu, textures)
    drawn_by(materials, gpu, textures)
    gpu.build_all()

    given = [("surface:metalness", [0.875])]
    (edited,) = drawn_by(materials, gpu, StandInTextures(document, images=IMAGES, given=given))

    assert not draws_with_its_values_built_in(edited)
    assert not any("built in from this frame on" in line for line in logged)


def test_a_material_whose_values_have_not_rested_asks_for_no_other_kernel(document: Path, logged):
    gpu, textures = StandInGpu(), StandInTextures(document, images=IMAGES)
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)

    for _frame in range(5):
        drawn_by(materials, gpu, textures)

    assert len(gpu.requests) == 1


def test_a_material_rests_longer_before_each_kernel_past_the_first_few(document: Path, monkeypatch, logged):
    now = 0.0
    monkeypatch.setattr(scene_render_values_built_in.time, "monotonic", lambda: now)
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, StandInTextures(document, images=IMAGES))

    # A wire giving another value every five seconds, for an hour.
    for step in range(720):
        textures = StandInTextures(document, images=IMAGES, given=[("surface:metalness", [step / 1024])])
        for _frame in range(2):
            drawn_by(materials, gpu, textures)
            gpu.build_all()
            now += 2.5

    assert len(gpu.requests) - 1 == scene_render_values_built_in.KERNELS_MADE_SOON


def test_a_kernel_reading_no_uniform_is_bound_none(document: Path, rests, logged):
    gpu, textures = StandInGpu(), StandInTextures(document, images=IMAGES)
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)
    drawn_by(materials, gpu, textures)
    drawn_by(materials, gpu, textures)
    gpu.build_all()
    built_in = gpu.requests[1].kernel()
    built_in.binding_names = [name for name in built_in.binding_names if name != PIXEL_UNIFORM_BUFFER]

    (drawn,) = drawn_by(materials, gpu, textures)

    assert drawn.kernel is built_in and PIXEL_UNIFORM_BUFFER not in drawn.arguments["bindings"]


def test_a_refused_kernel_leaves_the_material_reading_its_values(document: Path, rests, logged):
    gpu, textures = StandInGpu(), StandInTextures(document, images=IMAGES)
    materials = a_scene_render_s_materials(gpu)
    (reading,) = ready_passes(materials, gpu, textures)
    drawn_by(materials, gpu, textures)
    drawn_by(materials, gpu, textures)
    gpu.requests[1].state, gpu.requests[1].refusal = "refused", "no room"

    drawn = [drawn_by(materials, gpu, textures)[0] for _frame in range(4)]

    assert all(each.kernel is reading.kernel for each in drawn) and len(gpu.requests) == 2
    assert sum("no room" in line for line in logged) == 1


#: What the shaders may leave out, by how a scene that has it differs from one that has none of it.
WHAT_A_SCENE_MAY_HOLD = {
    "DISK_LIGHTS": ("lights", [("/World/Lamp", "disk")]),
    "LIGHTS_PAST_THOSE_AT_HAND": ("lights", [("/World/Lamp", "rect")] * (MOST_LIGHTS_AT_HAND + 1)),
    "CARDS_CAST_SHADOWS": ("card_shadow_casters", (0, 6)),
    "THE_DOME_HOLDS_SUNS": ("environment", ("/sky.exr", 2, 1, "rgba16_float", [0.0] * 9)),
}


@pytest.mark.parametrize("name", WHAT_A_SCENE_MAY_HOLD)
def test_what_the_scene_is_without_is_left_out_until_it_gains_it(name: str, document: Path, rests, logged):
    gpu, textures = StandInGpu(), StandInTextures(document, images=IMAGES)
    materials = a_scene_render_s_materials(gpu)
    (reading,) = ready_passes(materials, gpu, textures)
    drawn_by(materials, gpu, textures)
    drawn_by(materials, gpu, textures)
    assert f"static const bool {name} = false;" in gpu.requests[1].arguments["fragment_source"]
    gpu.build_all()
    assert draws_with_its_values_built_in(drawn_by(materials, gpu, textures)[0])

    gained = StandInTextures(document, images=IMAGES)
    setattr(gained, *WHAT_A_SCENE_MAY_HOLD[name])
    (drawn,) = drawn_by(materials, gpu, gained)

    assert drawn.kernel is reading.kernel, "what the scene gains lights its surfaces in the same frame"
    assert f"static const bool {name} = true;" in gpu.requests[0].arguments["fragment_source"]
    drawn_by(materials, gpu, gained)
    assert f"static const bool {name} = true;" in gpu.requests[2].arguments["fragment_source"]


def test_a_surface_reads_the_atlas_for_a_faces_shadow_unless_rays_find_every_one(document: Path, rests, logged):
    gpu, textures = StandInGpu(), StandInTextures(document, images=IMAGES)
    materials = a_scene_render_s_materials(gpu)
    built_in = materials.surfaces.values_built_in
    ready_passes(materials, gpu, textures)

    def drawn(traced: bool):
        built_in.every_face_is_traced = traced
        return drawn_by(materials, gpu, textures)[0].kernel

    # The picture, whose shadows are traced, and the editor view, whose are not, in turns.
    for _frame in range(3):
        drawn(True), drawn(False)
        gpu.build_all()
    in_the_picture, in_the_editor_view = drawn(True), drawn(False)

    assert draws_with_its_values_built_in(drawn_by(materials, gpu, textures)[0]) and in_the_picture is not in_the_editor_view
    sources = [request.arguments["fragment_source"] for request in gpu.requests[1:]]
    assert len(sources) == 2, "each is asked for once, whatever the other draws in between"
    told = [f"static const bool {A_FACES_SHADOW_IS_IN_THE_ATLAS} = false;" in source for source in sources]
    assert sorted(told) == [False, True], "the editor view goes on reading the atlas"


#: A triangle bound to no material, drawn as a Preview Surface, and a disk light where there is one.
A_TRIANGLE_USDA = """#usda 1.0
def Mesh "Bare"
{
    int[] faceVertexCounts = [3]
    int[] faceVertexIndices = [0, 1, 2]
    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
}
"""
A_DISK_LIGHT_USDA = """
def DiskLight "Lamp"
{
}
"""


def test_a_preview_surface_draws_without_what_the_scene_has_none_of(tmp_path: Path, rests, logged):
    drawings = []
    for name, scene in (("without", A_TRIANGLE_USDA), ("lit", A_TRIANGLE_USDA + A_DISK_LIGHT_USDA)):
        written, scratch = tmp_path / f"{name}.usda", tmp_path / name
        written.write_text(scene)
        scratch.mkdir()
        drawings.append(_native.SceneStage(written, "", scratch).drawing_textures())
    without, lit = drawings
    gpu = StandInGpu()
    materials = a_scene_render_s_materials(gpu)
    (reading,) = ready_passes(materials, gpu, without)
    drawn_by(materials, gpu, without)
    drawn_by(materials, gpu, without)
    gpu.build_all()

    (smaller,) = drawn_by(materials, gpu, without)
    (gained,) = drawn_by(materials, gpu, lit)

    assert smaller.kernel.label.endswith("with what the scene holds") and gained.kernel is reading.kernel
    read, left_out = (request.arguments["fragment_source"] for request in gpu.requests[:2])
    assert reading_none_of(read, what_it_is_without(without)) == left_out != read


def test_a_shader_with_its_values_built_in_compiles_to_far_less(document: Path, tmp_path: Path):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    kind = SurfaceKind(MaterialXDocument(str(document), None), False)
    reading = generated_shader(kind)
    built_in = with_values_built_in(reading, members_given(reading, [("surface:base_color", [0.25, 0.5, 0.75])]))
    instructions = []
    read, drawn = (surface_fragment(kind, shader, BINDINGS) for shader in (reading, built_in))
    without = reading_none_of(drawn, what_it_is_without(StandInTextures(document)) | {A_FACES_SHADOW_IS_IN_THE_ATLAS})
    for name, source in (("reading", read), ("built_in", drawn), ("without", without)):
        (tmp_path / f"{name}.slang").write_text(source)
        compiled = subprocess.run(
            [slangc, f"{name}.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv-asm", "-O3", "-o", f"{name}.asm"],
            cwd=tmp_path, capture_output=True, text=True,
        )
        assert compiled.returncode == 0, compiled.stderr[-4000:]
        instructions.append(len(re.findall(r"\bOp\w+", (tmp_path / f"{name}.asm").read_text())))

    assert instructions[1] < 0.6 * instructions[0], "what its values turn off is left out"
    assert instructions[2] < 0.6 * instructions[1], "so is what the scene is without"
    assert built_in.uniforms == reading.uniforms, "its values lie where they did"
