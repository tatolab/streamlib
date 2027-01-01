# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A part of the surfaces' shaders is left out of them, to measure what it costs: the shaders then
hold none of it, and the log says from when no surface is drawn with it."""

from __future__ import annotations

import re
import shutil
import subprocess
from pathlib import Path
from typing import get_args

import pytest
from materialx_stand_ins import StandInGpu, StandInTextures, a_scene_render_s_materials, drawn_by, ready_passes
from test_materialx_relief import a_document as a_document_in_relief
from test_scene_materialx_inputs import PARQUET, logged
from test_scene_render_values_built_in import IMAGES, rests

from tatolab.scene.scene_render_dome_suns import SUNS_SPECULAR_BINDING
from tatolab.scene.scene_render_images import CLAMPED_IMAGES_BINDING, IMAGES_BINDING
from tatolab.scene.scene_render_left_out import PARTS, LeftOut
from tatolab.scene.scene_render_materialx import BINDINGS
from tatolab.scene.scene_render_shadows import SHADOW_ATLAS_BINDING
from tatolab.scene.scene_render_surface_shaders import MaterialXDocument, SurfaceKind, generated_shader, surface_fragment
from tatolab.scene.scene_render_values_built_in import reading_none_of, samplers_read

__all__ = ["logged", "rests"]

NO_SUNS = frozenset({"THE_DOME_HOLDS_SUNS"})


@pytest.fixture
def document(tmp_path: Path) -> Path:
    written = tmp_path / "parquet.mtlx"
    written.write_text(PARQUET)
    return written


def drawn_frames(materials, gpu, textures, frames: int = 3):
    for _frame in range(frames):
        (drawn,) = drawn_by(materials, gpu, textures)
    return drawn


def test_every_part_that_can_be_named_is_one_the_shaders_hold(document: Path):
    assert set(get_args(LeftOut)) == {"nothing", *PARTS}
    kind = SurfaceKind(MaterialXDocument(str(document), None), False)
    fragment = surface_fragment(kind, generated_shader(kind), BINDINGS)
    for part in PARTS.values():
        assert fragment.count(f"static const bool {part.constant} = true;") == 1


@pytest.mark.parametrize("left_out", PARTS)
def test_a_part_is_left_out_of_the_shaders_until_it_is_asked_for_again(left_out, document: Path, rests, logged):
    gpu, textures = StandInGpu(), StandInTextures(document, images=IMAGES)
    materials = a_scene_render_s_materials(gpu)
    (reading,) = ready_passes(materials, gpu, textures)
    drawn_frames(materials, gpu, textures)
    gpu.build_all()
    with_it = drawn_frames(materials, gpu, textures)
    assert with_it.kernel is not reading.kernel
    said = f"without {PARTS[left_out].in_words} from now on"

    materials.surfaces.values_built_in.left_out = left_out
    waiting = drawn_frames(materials, gpu, textures)
    assert waiting.kernel is reading.kernel and not any(said in line for line in logged), "the picture stays as it was"
    gpu.build_all()
    without = drawn_frames(materials, gpu, textures)

    assert without.kernel is gpu.requests[-1].built
    assert f"static const bool {PARTS[left_out].constant} = false;" in gpu.requests[-1].arguments["fragment_source"]
    assert sum(said in line for line in logged) == 1
    materials.surfaces.values_built_in.left_out = "nothing"
    (again,) = drawn_by(materials, gpu, textures)
    assert again.kernel is reading.kernel, "the part is back in the same frame"


def test_a_shader_the_gpu_refuses_without_a_part_is_never_said_to_be_without_it(document: Path, rests, logged):
    gpu, textures = StandInGpu(), StandInTextures(document, images=IMAGES)
    materials = a_scene_render_s_materials(gpu)
    ready_passes(materials, gpu, textures)
    materials.surfaces.values_built_in.left_out = "lights"
    drawn_frames(materials, gpu, textures)
    gpu.requests[-1].state, gpu.requests[-1].refusal = "refused", "no room"

    drawn_frames(materials, gpu, textures)

    assert any("no room" in line for line in logged)
    assert not any("from now on" in line for line in logged)


def compiled_spirv(source: str, name: str, scratch: Path) -> str:
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (scratch / f"{name}.slang").write_text(source)
    compiled = subprocess.run(
        [slangc, f"{name}.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv-asm", "-O3", "-o", f"{name}.asm"],
        cwd=scratch, capture_output=True, text=True,
    )
    assert compiled.returncode == 0, compiled.stderr[-4000:]
    return (scratch / f"{name}.asm").read_text()


#: The bindings a surface's kernel is given a sampler for.
SAMPLED = (IMAGES_BINDING, CLAMPED_IMAGES_BINDING, BINDINGS.specular, SUNS_SPECULAR_BINDING, SHADOW_ATLAS_BINDING)


@pytest.mark.parametrize("without_suns", (False, True))
@pytest.mark.parametrize("in_relief", (False, True))
def test_a_shader_without_a_part_holds_less_and_reads_what_it_is_given_samplers_for(
    in_relief: bool, without_suns: bool, document: Path, tmp_path: Path
):
    document = a_document_in_relief(tmp_path) if in_relief else document
    kind = SurfaceKind(MaterialXDocument(str(document), None), False)
    whole = surface_fragment(kind, generated_shader(kind), BINDINGS)
    size = {}
    for left_out in get_args(LeftOut):
        missing = (NO_SUNS if without_suns else frozenset()) | (
            {PARTS[left_out].constant} if left_out != "nothing" else set()
        )
        spirv = compiled_spirv(reading_none_of(whole, missing), left_out, tmp_path)
        size[left_out] = len(re.findall(r"\bOp\w+", spirv))
        read = {name for name in SAMPLED if re.search(rf'OpName %\w+ "{name}"', spirv)}
        assert read == set(samplers_read(dict.fromkeys(SAMPLED), missing, BINDINGS.specular)), left_out
    assert all(size[part] < size["nothing"] for part in PARTS)
    assert size["lights"] < size["shadows"]
