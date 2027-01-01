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
from tatolab.scene.materialx_shaders import generated_shader_of, the_document_at
from tatolab.scene.materialx_textures_left_out import stand_in_for
from tatolab.scene.preview_surface_materialx import SurfaceShape, TextureFed, generated_preview_surface_shader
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
    edited = StandInTextures(document, images=IMAGES, given=[("surface:metalness", [0.875])])
    drawn_frames(materials, gpu, edited)
    gpu.build_all()
    drawn_frames(materials, gpu, edited)
    about_it = [line for line in logged if "from now on" in line or " again, until" in line]
    assert [said in line for line in about_it] == [True, False, True], "a value edited brings the part back a while"
    materials.surfaces.values_built_in.left_out = "nothing"
    (again,) = drawn_by(materials, gpu, textures)
    assert again.kernel is reading.kernel, "the part is back in the same frame"
    assert sum("leaves nothing out of its surfaces from this frame on" in line for line in logged) == 1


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


#: A document whose images feed the surface's color, its glow, its normal through a graph of its own and
#: its opacity, as one each is named.
IMAGES_OF_EVERY_KIND = """<?xml version="1.0"?>
<materialx version="1.39" colorspace="lin_rec709">
  <image name="paint" type="color3"><input name="file" type="filename" value="./paint.png" /></image>
  <image name="neon" type="color3"><input name="file" type="filename" value="./neon.png" /></image>
  <multiply name="brighter" type="color3"><input name="in1" type="color3" nodename="neon" /><input name="in2" type="float" value="4.0" /></multiply>
  <image name="cut_out" type="float"><input name="file" type="filename" value="./cut_out.png" /></image>
  <nodegraph name="relief">
    <image name="bumps" type="vector3"><input name="file" type="filename" value="./bumps.png" /></image>
    <normalmap name="bumped" type="vector3"><input name="in" type="vector3" nodename="bumps" /></normalmap>
    <image name="worn" type="float"><input name="file" type="filename" value="./worn.png" /></image>
    <output name="normal" type="vector3" nodename="bumped" />
    <output name="roughness" type="float" nodename="worn" />
  </nodegraph>
  <open_pbr_surface name="surface" type="surfaceshader">
    <input name="base_color" type="color3" nodename="paint" />
    <input name="emission_color" type="color3" nodename="brighter" />
    <input name="geometry_opacity" type="float" nodename="cut_out" />
    <input name="geometry_normal" type="vector3" nodegraph="relief" output="normal" />
    <input name="specular_roughness" type="float" nodegraph="relief" output="roughness" />
  </open_pbr_surface>
  <surfacematerial name="look" type="material"><input name="surfaceshader" type="surfaceshader" nodename="surface" /></surfacematerial>
</materialx>"""


def stood_in_for(source: str) -> "dict[str, str]":
    """What `source` sets in place of a texture ahead of the call reading each of its own."""
    return {
        texture: texel
        for texel, texture in re.findall(r"in_place_of_a_texture = (float4\(.*?\));\n +\w+\((\w+_file)\b", source)
    }


def test_a_texture_left_out_reads_as_what_changes_the_picture_least(tmp_path: Path):
    (tmp_path / "every.mtlx").write_text(IMAGES_OF_EVERY_KIND)
    kind = SurfaceKind(MaterialXDocument(str(tmp_path / "every.mtlx"), None), False)
    flat, black = "float4(0.5, 0.5, 1.0, 1.0)", "float4(0.0, 0.0, 0.0, 1.0)"
    opaque, gray = "float4(1.0, 1.0, 1.0, 1.0)", "float4(0.5, 0.5, 0.5, 1.0)"
    fragment = surface_fragment(kind, generated_shader(kind), BINDINGS)
    stood_in = {name.removeprefix("relief_"): texel for name, texel in stood_in_for(fragment).items()}
    assert stood_in == {
        "paint_file": gray, "neon_file": black, "cut_out_file": opaque, "bumps_file": flat, "worn_file": gray,
    }

    preview = (TextureFed("diffuseColor", "rgb", True), TextureFed("emissiveColor", "rgb", True), TextureFed("normal", "rgb", False))
    source = generated_preview_surface_shader(preview, False).pixel_source
    assert sorted(stood_in_for(source).values()) == [black, gray, flat]


#: A graph that takes the files of its images, one of which feeds both a strength of its normal and the
#: metalness, a node of the document's own that reads a normal map, and light given off by an image.
IMAGES_BY_OTHER_WAYS = """<?xml version="1.0"?>
<materialx version="1.39" colorspace="lin_rec709">
  <nodedef name="ND_dented" node="dented"><output name="out" type="vector3" /></nodedef>
  <nodegraph name="NG_dented" nodedef="ND_dented">
    <image name="dents" type="vector3"><input name="file" type="filename" value="./dents.png" /></image>
    <output name="out" type="vector3" nodename="dents" />
  </nodegraph>
  <nodegraph name="body">
    <input name="color_path" type="filename" value="./color.png" />
    <input name="packed_path" type="filename" value="./packed.png" />
    <image name="color" type="color3"><input name="file" type="filename" interfacename="color_path" /></image>
    <image name="packed" type="vector3"><input name="file" type="filename" interfacename="packed_path" /></image>
    <separate3 name="each" type="multioutput"><input name="in" type="vector3" nodename="packed" /></separate3>
    <dented name="dents_in" type="vector3" />
    <multiply name="strength" type="vector3"><input name="in1" type="vector3" nodename="dents_in" /><input name="in2" type="float" nodename="each" output="outx" /></multiply>
    <normalmap name="turned" type="vector3"><input name="in" type="vector3" nodename="strength" /></normalmap>
    <output name="color_out" type="color3" nodename="color" />
    <output name="metal_out" type="float" nodename="each" output="outz" />
    <output name="normal_out" type="vector3" nodename="turned" />
  </nodegraph>
  <image name="sign" type="color3"><input name="file" type="filename" value="./sign.png" /></image>
  <uniform_edf name="shine" type="EDF"><input name="color" type="color3" nodename="sign" /></uniform_edf>
  <oren_nayar_diffuse_bsdf name="matte" type="BSDF">
    <input name="color" type="color3" nodegraph="body" output="color_out" />
    <input name="roughness" type="float" nodegraph="body" output="metal_out" />
    <input name="normal" type="vector3" nodegraph="body" output="normal_out" />
  </oren_nayar_diffuse_bsdf>
  <surface name="surface" type="surfaceshader"><input name="bsdf" type="BSDF" nodename="matte" /><input name="edf" type="EDF" nodename="shine" /></surface>
  <surfacematerial name="look" type="material"><input name="surfaceshader" type="surfaceshader" nodename="surface" /></surfacematerial>
</materialx>"""


def test_a_texture_is_told_by_what_it_reaches_through_graphs_and_nodes_of_the_document_s_own(tmp_path: Path):
    (tmp_path / "ways.mtlx").write_text(IMAGES_BY_OTHER_WAYS)
    doc = the_document_at(tmp_path / "ways.mtlx")
    assert {path: stand_in_for(doc, path) for path in (
        "body/color_path", "body/packed_path", "NG_dented/dents/file", "sign/file",
    )} == {
        "body/color_path": "float4(0.5, 0.5, 0.5, 1.0)",
        "body/packed_path": "float4(0.5, 0.5, 0.5, 1.0)",
        "NG_dented/dents/file": "float4(0.5, 0.5, 1.0, 1.0)",
        "sign/file": "float4(0.0, 0.0, 0.0, 1.0)",
    }
    source = generated_shader_of(doc, "ways").pixel_source
    assert len(set(re.findall(r"^ +in_place_of_a_texture = (.*);", source, re.M))) == 3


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


def a_tiled_document_with_noise(folder: Path) -> Path:
    """Its color an image tiled by hexagons, read with its own slopes, dimmed by noise."""
    written = folder / "tiled.mtlx"
    written.write_text("""<?xml version="1.0"?>
<materialx version="1.39" colorspace="lin_rec709">
  <hextiledimage name="tiles" type="color3"><input name="file" type="filename" value="./tiles.png" /></hextiledimage>
  <noise2d name="grain" type="float" />
  <fractal2d name="clouds" type="float" />
  <worleynoise2d name="cells" type="float" />
  <add name="both" type="float"><input name="in1" type="float" nodename="grain" /><input name="in2" type="float" nodename="clouds" /></add>
  <add name="all" type="float"><input name="in1" type="float" nodename="both" /><input name="in2" type="float" nodename="cells" /></add>
  <open_pbr_surface name="surface" type="surfaceshader">
    <input name="base_color" type="color3" nodename="tiles" />
    <input name="specular_roughness" type="float" nodename="all" />
  </open_pbr_surface>
  <surfacematerial name="look" type="material"><input name="surfaceshader" type="surfaceshader" nodename="surface" /></surfacematerial>
</materialx>""")
    return written


#: A Preview Surface of clear glass, which reads no texture.
GLASS = SurfaceKind(SurfaceShape((), "UsdPreviewSurface", True), True)


@pytest.mark.parametrize("without_suns", (False, True))
@pytest.mark.parametrize("surface", ("flat", "in relief", "tiled, with noise", "glass"))
def test_a_shader_without_a_part_holds_less_and_reads_what_it_is_given_samplers_for(
    surface: str, without_suns: bool, document: Path, tmp_path: Path
):
    if surface == "glass":
        kind = GLASS
    else:
        made = {"in relief": a_document_in_relief, "tiled, with noise": a_tiled_document_with_noise}.get(surface)
        kind = SurfaceKind(MaterialXDocument(str(made(tmp_path) if made else document), None), False)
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
    assert all(size[part] < size["nothing"] for part in PARTS if surface != "glass" or part != "textures")
    assert size["lights"] < size["shadows"]
