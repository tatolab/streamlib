# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A MaterialX material's pixel shader is the one MaterialX's Slang generator writes, its
textures turned into combined samplers of their own names and its values laid out as std140
lays out its `cbuffer`."""

from __future__ import annotations

import dataclasses
import re
import shutil
import struct
import subprocess
from pathlib import Path

import pytest

from tatolab.scene.materialx_relief import generated_material_shader
from tatolab.scene.materialx_shaders import (
    DOME_REFLECTION_LEFT_BY_THE_BOUNCE,
    MaterialXShaderNotGenerated,
    scene_render_fragment,
    std140_members,
)
from tatolab.scene.preview_surface_materialx import where_the_eye_lies
from tatolab.scene.scene_render_surface_shaders import (
    MaterialXDocument,
    SurfaceKind,
    document_images,
    generated_shader,
    surface_fragment,
)

PARQUET = """<?xml version="1.0"?>
<materialx version="1.39" fileprefix="./">
  <standard_surface name="parquet_surface" type="surfaceshader">
    <input name="base_color" type="color3" nodename="parquet_color" />
    <input name="normal" type="vector3" nodename="parquet_normal_map" />
  </standard_surface>
  <surfacematerial name="parquet" type="material">
    <input name="surfaceshader" type="surfaceshader" nodename="parquet_surface" />
  </surfacematerial>
  <image name="parquet_color" type="color3">
    <input name="file" type="filename" value="parquet_diff.jpg" colorspace="srgb_texture" />
  </image>
  <image name="parquet_normal" type="vector3">
    <input name="file" type="filename" value="parquet_nor_gl.jpg" />
  </image>
  <normalmap name="parquet_normal_map" type="vector3">
    <input name="in" type="vector3" nodename="parquet_normal" />
  </normalmap>
</materialx>
"""


def the_parquet(tmp_path: Path) -> Path:
    document = tmp_path / "parquet.mtlx"
    document.write_text(PARQUET)
    return document


def test_the_shader_binds_each_texture_as_a_combined_sampler_of_its_own_name(tmp_path: Path):
    shader = generated_material_shader(the_parquet(tmp_path), "parquet")

    assert shader.textures == {
        "u_envRadiance": "",
        "u_envIrradiance": "",
        "parquet_color_file": "./parquet_diff.jpg",
        "parquet_normal_file": "./parquet_nor_gl.jpg",
    }
    for name in shader.textures:
        assert f"Sampler2D {name};" in shader.pixel_source
    assert "uniform SamplerTexture2D" not in shader.pixel_source, "no texture is left in the cbuffer"
    assert "float4 fragmentMain(VertexData _vd) : SV_Target" in shader.pixel_source
    assert shader.vertex_data_struct.startswith("struct VertexData")
    assert "float3 tangentWorld : tangentWorld;" in shader.vertex_data_struct


def test_the_values_are_laid_out_as_std140_lays_out_the_cbuffer(tmp_path: Path):
    uniforms = generated_material_shader(the_parquet(tmp_path)).uniforms

    assert [(member.name, member.offset) for member in uniforms.members][:6] == [
        ("u_envMatrix", 0),
        ("u_envLightIntensity", 64),
        ("u_envRadianceMips", 68),
        ("u_envRadianceSamples", 72),
        ("u_refractionTwoSided", 76),
        ("u_viewPosition", 80),
    ]
    packed = uniforms.packed({"u_viewPosition": (1.0, 2.0, 3.0), "u_envRadianceMips": 9})
    assert len(packed) == uniforms.size == 560
    assert struct.unpack_from("<3f", packed, 80) == (1.0, 2.0, 3.0)
    assert struct.unpack_from("<i", packed, 68) == (9,)
    assert struct.unpack_from("<f", packed, 64) == (1.0,), "a value the document gives is packed as given"


def test_a_material_s_values_hold_the_eye_where_it_is_said_to_lie(tmp_path: Path):
    shader = generated_material_shader(the_parquet(tmp_path))

    (at,) = where_the_eye_lies(shader)

    packed = shader.uniforms.packed({"u_viewPosition": (1.0, 2.0, 3.0)})
    assert struct.unpack_from("<3f", packed, at) == (1.0, 2.0, 3.0)


def test_std140_aligns_a_vector3_to_sixteen_bytes_and_rounds_the_block_up():
    uniforms = std140_members([("strength", "float", 0.5), ("tint", "color3", (1.0, 0.5, 0.25)), ("count", "integer", 3)])

    assert [(member.name, member.offset) for member in uniforms.members] == [("strength", 0), ("tint", 16), ("count", 28)]
    assert uniforms.size == 32


def test_a_document_that_does_not_read_or_holds_no_such_material_is_refused_with_why(tmp_path: Path):
    broken = tmp_path / "broken.mtlx"
    broken.write_text("<materialx><image></materialx>")
    with pytest.raises(MaterialXShaderNotGenerated, match="does not read"):
        generated_material_shader(broken)
    with pytest.raises(MaterialXShaderNotGenerated, match="holds no material `oak`; it holds parquet"):
        generated_material_shader(the_parquet(tmp_path), "oak")


def test_the_shader_as_a_scene_render_fragment_reads_the_drawings_images_and_the_dome_cubes(tmp_path: Path):
    from tatolab.scene.scene_render_materialx import BINDINGS
    from tatolab.scene.scene_render_shaders import SCENE_RENDER_SHARED_SLANG

    shader = generated_material_shader(the_parquet(tmp_path), "parquet")
    images = document_images(
        shader, [("./parquet_nor_gl.jpg", 7), ("./parquet_diff.jpg", 3), ("parquet_diff.jpg", 9)], {}, 16
    )
    assert images == {"parquet_color_file": 3, "parquet_normal_file": 7}, "matched by the file as the document names it"

    fragment = scene_render_fragment(shader, images, SCENE_RENDER_SHARED_SLANG, BINDINGS)

    assert "#define parquet_color_file images[3]" in fragment
    assert "#define parquet_normal_file images[7]" in fragment
    assert not re.search(r"\bu_env(Radiance|Irradiance)\b", fragment), "the cubes take the place of both images"
    assert "domes_reflected(environment_specular, L," in fragment
    assert DOME_REFLECTION_LEFT_BY_THE_BOUNCE in fragment, "a room's walls hide the dome it reflects"
    assert "    discard_what_is_not_drawn(fragment);" in fragment, "it drops what the color pass drops"
    assert f"min(out1.rgb, {BINDINGS.brightest!r})" in fragment
    assert "domes_scattered(environment_irradiance, N, min(1.0, scene_bounced_light.a))" in fragment
    assert f"[[vk::binding({BINDINGS.uniforms_binding}, 0)]] cbuffer pixelCB" in fragment
    assert "float4 main(VertexToFragment fragment) : SV_Target" in fragment
    assert "_vd.texcoord_0 = fragment.texture_coordinates;" in fragment
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc is not on PATH to compile the fragment with")
    (tmp_path / "fragment.slang").write_text(fragment)
    compiled = subprocess.run(
        [slangc, "fragment.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "fragment.spv"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert compiled.returncode == 0, compiled.stderr


def test_the_fragment_s_reflected_dome_light_gives_way_to_the_scene_s_reflections_as_the_color_pass_s_does(tmp_path: Path):
    from tatolab.scene.scene_render_materialx import BINDINGS
    from tatolab.scene.scene_render_reflections import SCENE_REFLECTIONS_BINDING, SCENE_REFLECTIONS_NEARNESS_BINDING
    from tatolab.scene.scene_render_color_pass_bindings import (
        SCENE_REFLECTIONS_BINDING_NUMBER,
        SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER,
    )
    from tatolab.scene.scene_render_shaders import SCENE_RENDER_SHARED_SLANG

    shader = generated_material_shader(the_parquet(tmp_path), "parquet")
    images = document_images(shader, [("./parquet_nor_gl.jpg", 7), ("./parquet_diff.jpg", 3)], {}, 16)
    fragment = scene_render_fragment(shader, images, SCENE_RENDER_SHARED_SLANG, BINDINGS)

    assert f"[[vk::binding({SCENE_REFLECTIONS_BINDING_NUMBER}, 0)]] Sampler2D {SCENE_REFLECTIONS_BINDING};" in fragment
    assert f"[[vk::binding({SCENE_REFLECTIONS_NEARNESS_BINDING_NUMBER}, 0)]] Sampler2D {SCENE_REFLECTIONS_NEARNESS_BINDING};" in fragment
    assert SCENE_REFLECTIONS_BINDING_NUMBER > BINDINGS.uniforms_binding, "past the slot of the material's own values"
    entry = fragment[fragment.index("float4 main(VertexToFragment fragment) : SV_Target") :]
    assert "scene_reflection = scene_reflection_reaching(fragment.clip_position, fragment.camera_depth);" in entry
    radiance = fragment[fragment.index("float3 mx_environment_radiance(") :]
    radiance = radiance[: radiance.index("\n}\n")]
    assert "scene_reflected_over(fd.refraction, domes_reflected(environment_specular, L," in radiance
    irradiance = fragment[fragment.index("float3 mx_environment_irradiance(") :]
    assert "scene_reflection" not in irradiance[: irradiance.index("\n}\n")], "the light it scatters is the dome's"


def test_a_shader_whose_environment_lighting_is_written_otherwise_is_refused_with_why(tmp_path: Path):
    from tatolab.scene.scene_render_materialx import BINDINGS
    from tatolab.scene.scene_render_shaders import SCENE_RENDER_SHARED_SLANG

    shader = generated_material_shader(the_parquet(tmp_path), "parquet")
    changed = dataclasses.replace(shader, pixel_source=shader.pixel_source.replace("mx_latlong_alpha_to_lod(avgAlpha)", "0.0"))
    with pytest.raises(MaterialXShaderNotGenerated, match="reads its environment otherwise"):
        scene_render_fragment(changed, {"parquet_color_file": 0, "parquet_normal_file": 1}, SCENE_RENDER_SHARED_SLANG, BINDINGS)


def test_a_document_reading_a_second_set_of_texture_coordinates_is_refused_with_why(tmp_path: Path):
    """Fail-without-fix: it reads zeros, as the drawing lays out no second set for a document."""
    from tatolab.scene.scene_render_materialx import BINDINGS

    kind = SurfaceKind(MaterialXDocument(str(the_parquet(tmp_path)), "parquet"), see_through=False)
    shader = generated_shader(kind)
    of_two_sets = re.sub(r"(\w+ texcoord_)0( : \w+;)", r"\g<0>\n    \g<1>1\g<2>", shader.vertex_data_struct)
    assert "texcoord_1" in of_two_sets
    with pytest.raises(MaterialXShaderNotGenerated, match="texcoord_1"):
        surface_fragment(kind, dataclasses.replace(shader, vertex_data_struct=of_two_sets), BINDINGS)


def test_the_fragment_lights_the_material_with_the_scene_s_lights_in_their_shadows(tmp_path: Path):
    from tatolab.scene.scene_render_materialx import BINDINGS
    from tatolab.scene.scene_render_shaders import SCENE_RENDER_SHARED_SLANG

    shader = generated_material_shader(the_parquet(tmp_path), "parquet")
    fragment = scene_render_fragment(shader, {"parquet_color_file": 0, "parquet_normal_file": 1}, SCENE_RENDER_SHARED_SLANG, BINDINGS)

    assert not re.search(r"\bu_lightData\b", fragment), "MaterialX's light list is neither read nor bound"
    assert "return countbits(yet_to_shine.x) + countbits(yet_to_shine.y) + past;" in fragment, (
        "the loop runs over those of the scene's lights that shine from a point"
    )
    assert "light_reaching(activeLightIndex, vd.positionWorld, normalize(vd.normalWorld), u_viewPosition, lightShader);" in fragment
    assert "texel_of(records, view.first_light_texel + light * TEXELS_PER_LIGHT + texel)" in fragment, "each read from the records the color pass reads"
    assert "radiance *= shadow_reaching(light, position, surface_normal, l, center);" in fragment
    assert "Sampler2D shadow_atlas;" in fragment, "in the color pass's shadows"
    assert fragment.index("float shadow_reaching(") < fragment.index("void light_reaching("), "declared before it is read"


def test_the_fragment_tells_how_many_rect_and_disk_lights_it_worked_out_once_it_is_lit(tmp_path: Path):
    from tatolab.scene.scene_render_materialx import BINDINGS
    from tatolab.scene.scene_render_matte import MatteKernels
    from tatolab.scene.scene_render_shaders import SCENE_RENDER_SHARED_SLANG

    from scene_render_stand_ins import FullGpuStandIn

    shader = generated_material_shader(the_parquet(tmp_path), "parquet")
    gpu = FullGpuStandIn()
    MatteKernels(gpu, str(tmp_path), {"samplers": {}}, BINDINGS)

    images = {"parquet_color_file": 0, "parquet_normal_file": 1}
    lit = [scene_render_fragment(shader, images, SCENE_RENDER_SHARED_SLANG, BINDINGS), *(kernel.arguments["fragment_source"] for kernel in gpu.kernels)]
    for fragment in lit:
        told = re.findall(r'printf\("tells ([^:]*): %u", (\w+)\);', fragment)
        assert told == [
            ("rect and disk lights, scattered", "area_lights_scattered"),
            ("rect and disk lights, mirrored", "area_lights_mirrored"),
            ("rect and disk lights to choose from", "area_lights_to_choose_from"),
        ]
        assert fragment.index('printf("tells') > fragment.rindex("area_lights_reach(")


def test_a_shader_whose_light_loop_is_written_otherwise_is_refused_with_why(tmp_path: Path):
    from tatolab.scene.scene_render_materialx import BINDINGS
    from tatolab.scene.scene_render_shaders import SCENE_RENDER_SHARED_SLANG

    shader = generated_material_shader(the_parquet(tmp_path), "parquet")
    changed = dataclasses.replace(shader, pixel_source=shader.pixel_source.replace("u_lightData[activeLightIndex]", "u_lightData[0]"))
    with pytest.raises(MaterialXShaderNotGenerated, match="reads its lights otherwise"):
        scene_render_fragment(changed, {"parquet_color_file": 0, "parquet_normal_file": 1}, SCENE_RENDER_SHARED_SLANG, BINDINGS)
