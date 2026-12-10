# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""OCIO writes a transform's shader, and `ocio_transform` makes it the fragment a graphics kernel
runs: textures as combined samplers, live values as push constants, lookup tables as RGBA rows.
These read OCIO's own output; the GPU run is proven on the rig."""

from __future__ import annotations

import struct
from pathlib import Path

import numpy
import PyOpenColorIO as OCIO
import pytest

from core_nodes import ocio_transform


def a_cube_file(folder: Path, size: int = 5) -> Path:
    """A 3D LUT that squares red, keeps green and takes the square root of blue."""
    lines = [f"LUT_3D_SIZE {size}"]
    for blue in range(size):
        for green in range(size):
            for red in range(size):
                lines.append(f"{(red / (size - 1)) ** 2} {green / (size - 1)} {(blue / (size - 1)) ** 0.5}")
    cube = folder / "look.cube"
    cube.write_text("\n".join(lines) + "\n")
    return cube


def a_grade_then_a_cube(folder: Path) -> "tuple[OCIO.Config, OCIO.GroupTransform]":
    grade = OCIO.GradingPrimaryTransform(OCIO.GRADING_LOG)
    grade.makeDynamic()
    group = OCIO.GroupTransform()
    group.appendTransform(grade)
    group.appendTransform(OCIO.FileTransform(str(a_cube_file(folder)), interpolation=OCIO.INTERP_LINEAR))
    return OCIO.Config.CreateRaw(), group


def the_aces_display_transform() -> "tuple[OCIO.Config, OCIO.GroupTransform]":
    config = OCIO.Config.CreateFromBuiltinConfig("studio-config-latest")
    exposure = OCIO.ExposureContrastTransform()
    exposure.makeExposureDynamic()
    group = OCIO.GroupTransform()
    group.appendTransform(exposure)
    group.appendTransform(OCIO.ColorSpaceTransform("sRGB - Texture", "ACEScg"))
    group.appendTransform(OCIO.DisplayViewTransform("ACEScg", "sRGB - Display", "ACES 2.0 - SDR 100 nits (Rec.709)"))
    return config, group


def shader_and_description(
    config_and_transform: "tuple[OCIO.Config, OCIO.Transform]",
) -> "tuple[ocio_transform.OcioShader, object]":
    description = ocio_transform.shader_description(*config_and_transform)
    return ocio_transform.shader_of(description.getShaderText()), description


def test_each_texture_becomes_a_combined_sampler_read_without_its_sampler():
    shader, description = shader_and_description(the_aces_display_transform())
    names = [texture.textureName for texture in description.getTextures()]
    assert names and shader.tables == tuple(names)
    for name in names:
        assert f"Sampler2D {name};" in shader.fragment_source
        assert f"{name}Sampler" not in shader.fragment_source, "every read of it drops OCIO's sampler"
        assert f"{name}.Sample(" in shader.fragment_source
    assert "Texture1D" not in shader.fragment_source, "1D tables come as 2D textures"
    assert f"Sampler2D {ocio_transform.PICTURE_BINDING};" in shader.fragment_source


def test_a_3d_table_becomes_a_volume_sampler(tmp_path: Path):
    shader, description = shader_and_description(a_grade_then_a_cube(tmp_path))
    (volume,) = description.get3DTextures()
    assert shader.volumes == (volume.textureName,)
    assert f"Sampler3D {volume.textureName};" in shader.fragment_source


def test_live_values_are_push_constants_laid_out_alike_under_std430_and_scalar_layout(tmp_path: Path):
    shader, description = shader_and_description(a_grade_then_a_cube(tmp_path))
    offsets = {value.name: (value.kind, value.offset) for value in shader.live_values}
    uniforms = dict(description.getUniforms())
    assert set(offsets) == set(uniforms)
    for kind, offset in offsets.values():
        if kind == "float3":
            assert offset % 16 == 0, "a three-component value starts on 16 bytes"
    assert not any("uniform " in line for line in shader.fragment_source.splitlines()), "no loose uniform is left"
    assert "[[vk::push_constant]] ConstantBuffer<OcioLiveValues> ocio_live;" in shader.fragment_source
    assert shader.push_constant_size == 64
    assert "(ocio_live.ocio_grading_primary_localBypass != 0u)" in shader.fragment_source, "a bool is a uint"


def test_a_change_to_a_dynamic_property_changes_the_packed_live_values(tmp_path: Path):
    shader, description = shader_and_description(a_grade_then_a_cube(tmp_path))
    before = ocio_transform.pack_live_values(shader, dict(description.getUniforms()))
    grade = description.getDynamicProperty(OCIO.DYNAMIC_PROPERTY_GRADING_PRIMARY)
    values = grade.getGradingPrimary()
    values.saturation = 0.25
    grade.setGradingPrimary(values)
    after = ocio_transform.pack_live_values(shader, dict(description.getUniforms()))
    offset = next(value.offset for value in shader.live_values if value.name.endswith("_saturation"))
    assert struct.unpack_from("<f", after, offset)[0] == pytest.approx(0.25)
    assert before != after and len(after) == shader.push_constant_size


def test_a_live_value_that_is_an_array_is_refused_naming_it():
    curve = OCIO.GradingRGBCurveTransform(OCIO.GRADING_LOG)
    curve.makeDynamic()
    description = ocio_transform.shader_description(OCIO.Config.CreateRaw(), curve)
    with pytest.raises(ocio_transform.OcioShaderRefused, match="is an array"):
        ocio_transform.shader_of(description.getShaderText())


def test_a_red_table_spreads_over_rgb_and_an_rgb_table_keeps_its_three():
    red = ocio_transform.rgba_rows([0.25, 0.5], OCIO.GpuShaderDesc.TEXTURE_RED_CHANNEL, 2, 1)
    assert red.tolist() == [[[0.25, 0.25, 0.25, 1.0], [0.5, 0.5, 0.5, 1.0]]]
    rgb = ocio_transform.rgba_rows([1, 2, 3, 4, 5, 6], OCIO.GpuShaderDesc.TEXTURE_RGB_CHANNEL, 1, 2)
    assert rgb.tolist() == [[[1.0, 2.0, 3.0, 1.0]], [[4.0, 5.0, 6.0, 1.0]]]


def test_a_3d_tables_values_stack_its_slices_one_under_another(tmp_path: Path):
    _, description = shader_and_description(a_grade_then_a_cube(tmp_path))
    (volume,) = description.get3DTextures()
    edge = volume.edgeLen
    stacked = ocio_transform.rgba_rows(volume.getValues(), OCIO.GpuShaderDesc.TEXTURE_RGB_CHANNEL, edge, edge * edge)
    assert stacked.shape == (edge * edge, edge, 4)
    values = numpy.asarray(volume.getValues(), dtype=numpy.float32).reshape(edge, edge, edge, 3)
    assert numpy.array_equal(stacked[edge + 2, 3, :3], values[1, 2, 3]), "slice 1, row 2, column 3"


def test_live_values_past_what_push_constants_hold_are_refused_naming_their_size():
    primary = OCIO.GradingPrimaryTransform(OCIO.GRADING_LOG)
    primary.makeDynamic()
    tone = OCIO.GradingToneTransform(OCIO.GRADING_LOG)
    tone.makeDynamic()
    group = OCIO.GroupTransform()
    group.appendTransform(primary)
    group.appendTransform(tone)
    description = ocio_transform.shader_description(OCIO.Config.CreateRaw(), group)
    with pytest.raises(ocio_transform.OcioShaderRefused, match=r"take \d+ bytes, more than the 128"):
        ocio_transform.shader_of(description.getShaderText())


def test_a_table_value_past_a_half_float_is_refused_rather_than_uploaded_as_infinity():
    rows = numpy.array([[[70000.0, 1.0, 1.0, 1.0]]], dtype=numpy.float32)
    with pytest.raises(ocio_transform.OcioShaderRefused, match="values up to 70000"):
        ocio_transform.as_table_texels(rows)
    assert ocio_transform.as_table_texels(numpy.ones((1, 1, 4), dtype=numpy.float32)).dtype == numpy.float16
