# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""OCIO writes a transform's shader, and `tatolab.sdk.ocio_gpu` makes it the fragment a graphics kernel
runs: textures as combined samplers, live values as push constants, lookup tables as RGBA rows.
These read OCIO's own output; the GPU run is proven on the rig."""

from __future__ import annotations

import struct
from pathlib import Path
from typing import Any

import numpy
import pytest

from tatolab.sdk import ocio_gpu
from tatolab.sdk.ocio_gpu import OCIO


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


def a_grade_then_a_cube(folder: Path) -> "tuple[Any, Any]":
    grade = OCIO.GradingPrimaryTransform(OCIO.GRADING_LOG)
    grade.makeDynamic()
    group = OCIO.GroupTransform()
    group.appendTransform(grade)
    group.appendTransform(OCIO.FileTransform(str(a_cube_file(folder)), interpolation=OCIO.INTERP_LINEAR))
    return OCIO.Config.CreateRaw(), group


def the_aces_display_transform() -> "tuple[Any, Any]":
    config = OCIO.Config.CreateFromBuiltinConfig("studio-config-latest")
    exposure = OCIO.ExposureContrastTransform()
    exposure.makeExposureDynamic()
    group = OCIO.GroupTransform()
    group.appendTransform(exposure)
    group.appendTransform(OCIO.ColorSpaceTransform("sRGB - Texture", "ACEScg"))
    group.appendTransform(OCIO.DisplayViewTransform("ACEScg", "sRGB - Display", "ACES 2.0 - SDR 100 nits (Rec.709)"))
    return config, group


def shader_and_description(
    config_and_transform: "tuple[Any, Any]",
) -> "tuple[ocio_gpu.OcioShader, Any]":
    description = ocio_gpu.shader_description(*config_and_transform)
    return ocio_gpu.shader_of(description.getShaderText()), description


def test_each_texture_becomes_a_combined_sampler_read_without_its_sampler():
    shader, description = shader_and_description(the_aces_display_transform())
    names = [texture.textureName for texture in description.getTextures()]
    assert names and shader.tables == tuple(names)
    for name in names:
        assert f"Sampler2D {name};" in shader.fragment_source
        assert f"{name}Sampler" not in shader.fragment_source, "every read of it drops OCIO's sampler"
        assert f"{name}.Sample(" in shader.fragment_source
    assert "Texture1D" not in shader.fragment_source, "1D tables come as 2D textures"
    assert f"Sampler2D {ocio_gpu.PICTURE_BINDING};" in shader.fragment_source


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
    before = ocio_gpu.pack_live_values(shader, dict(description.getUniforms()))
    grade = description.getDynamicProperty(OCIO.DYNAMIC_PROPERTY_GRADING_PRIMARY)
    values = grade.getGradingPrimary()
    values.saturation = 0.25
    grade.setGradingPrimary(values)
    after = ocio_gpu.pack_live_values(shader, dict(description.getUniforms()))
    offset = next(value.offset for value in shader.live_values if value.name.endswith("_saturation"))
    assert struct.unpack_from("<f", after, offset)[0] == pytest.approx(0.25)
    assert before != after and len(after) == shader.push_constant_size


def test_a_live_value_that_is_an_array_is_refused_naming_it():
    curve = OCIO.GradingRGBCurveTransform(OCIO.GRADING_LOG)
    curve.makeDynamic()
    description = ocio_gpu.shader_description(OCIO.Config.CreateRaw(), curve)
    with pytest.raises(ocio_gpu.OcioShaderRefused, match="is an array"):
        ocio_gpu.shader_of(description.getShaderText())


def test_a_red_table_spreads_over_rgb_and_an_rgb_table_keeps_its_three():
    red = ocio_gpu.rgba_rows([0.25, 0.5], OCIO.GpuShaderDesc.TEXTURE_RED_CHANNEL, 2, 1)
    assert red.tolist() == [[[0.25, 0.25, 0.25, 1.0], [0.5, 0.5, 0.5, 1.0]]]
    rgb = ocio_gpu.rgba_rows([1, 2, 3, 4, 5, 6], OCIO.GpuShaderDesc.TEXTURE_RGB_CHANNEL, 1, 2)
    assert rgb.tolist() == [[[1.0, 2.0, 3.0, 1.0]], [[4.0, 5.0, 6.0, 1.0]]]


def test_a_3d_tables_values_stack_its_slices_one_under_another(tmp_path: Path):
    _, description = shader_and_description(a_grade_then_a_cube(tmp_path))
    (volume,) = description.get3DTextures()
    edge = volume.edgeLen
    stacked = ocio_gpu.rgba_rows(volume.getValues(), OCIO.GpuShaderDesc.TEXTURE_RGB_CHANNEL, edge, edge * edge)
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
    description = ocio_gpu.shader_description(OCIO.Config.CreateRaw(), group)
    with pytest.raises(ocio_gpu.OcioShaderRefused, match=r"take \d+ bytes, more than the 128"):
        ocio_gpu.shader_of(description.getShaderText())


def test_a_table_value_past_a_half_float_is_refused_rather_than_uploaded_as_infinity():
    rows = numpy.array([[[70000.0, 1.0, 1.0, 1.0]]], dtype=numpy.float32)
    with pytest.raises(ocio_gpu.OcioShaderRefused, match="values up to 70000"):
        ocio_gpu.as_table_texels(rows)
    assert ocio_gpu.as_table_texels(numpy.ones((1, 1, 4), dtype=numpy.float32)).dtype == numpy.float16


def test_a_log_picture_decoded_from_video_levels_is_taken_back_to_its_recorded_code_values():
    """S-Log3 is defined on the 10-bit code values the camera recorded; a decoder hands on
    `(code - 64) / 876`, which this takes back exactly before the transform reads it."""
    from types import SimpleNamespace

    config = OCIO.Config.CreateFromFile("ocio://studio-config-v5.0.0_aces-v2.1_ocio-v2.6")
    to_acescg = OCIO.ColorSpaceTransform(src="S-Log3 S-Gamut3.Cine", dst="ACEScg")
    codes = numpy.array([[95, 420, 420], [600, 512, 300], [940, 940, 940]], dtype=numpy.float32)
    decoded = numpy.ascontiguousarray((codes - 64) / 876)
    expected = numpy.ascontiguousarray(codes / 1023)
    config.getProcessor(to_acescg).getDefaultCPUProcessor().applyRGB(expected)

    taken_back = ocio_gpu.from_the_recorded_code_values(
        config, "S-Log3 S-Gamut3.Cine", SimpleNamespace(range="limited"), to_acescg
    )
    config.getProcessor(taken_back).getDefaultCPUProcessor().applyRGB(decoded)

    assert numpy.allclose(decoded, expected, atol=1e-6)
    for left_alone in (
        ocio_gpu.from_the_recorded_code_values(config, "S-Log3 S-Gamut3.Cine", SimpleNamespace(range="full"), to_acescg),
        ocio_gpu.from_the_recorded_code_values(config, "ACEScg", SimpleNamespace(range="limited"), to_acescg),
        ocio_gpu.from_the_recorded_code_values(config, "S-Log3 S-Gamut3.Cine", SimpleNamespace(range=None), to_acescg),
        ocio_gpu.from_the_recorded_code_values(config, "ACEScct", SimpleNamespace(range="limited"), to_acescg),
        ocio_gpu.from_the_recorded_code_values(
            config, "DaVinci Intermediate WideGamut", SimpleNamespace(range="limited"), to_acescg
        ),
    ):
        assert left_alone is to_acescg, (
            "a full-range picture, or one in a space that is not a camera's log curve, holds what the transform reads"
        )


def _a_batch(batch_number: "int | None", completed: "list[tuple[int, list[float]]]") -> Any:
    """A batch's reply as a node reads it: its number, and the times of each batch found complete."""
    from types import SimpleNamespace

    return SimpleNamespace(
        batch_number=batch_number,
        gpu_times_of_completed_batches=[
            SimpleNamespace(
                batch_number=number,
                gpu_time_of_each_pass=[(f"draw {index} of this batch", ms) for index, ms in enumerate(times)],
                gpu_execution_ms=sum(times),
            )
            for number, times in completed
        ],
    )


def _milliseconds_arrived_with(awaiting: ocio_gpu.BatchesAwaitingTheirGpuTimes, batch: Any) -> "list[float]":
    """The GPU's milliseconds on the whole of each list whose times `batch`'s reply carried."""
    return [sum(ms for _, ms in passes) for passes in awaiting.gpu_times_of_each_pass_arrived_with(batch)]


def test_only_the_gpu_times_of_the_batches_one_draw_submitted_are_its_own():
    """A lone draw filling a table is batch 1; the draw's own batches are 0 and 2. The reply of
    batch 2 carries the times of 0 and 1: only batch 0's are the draw's."""
    awaiting = ocio_gpu.BatchesAwaitingTheirGpuTimes()
    assert _milliseconds_arrived_with(awaiting, _a_batch(0, [])) == []
    assert _milliseconds_arrived_with(awaiting, _a_batch(2, [(0, [0.25, 0.5]), (1, [9.0])])) == [0.75]


def test_a_batch_waited_on_reports_its_own_gpu_times_in_its_own_reply():
    awaiting = ocio_gpu.BatchesAwaitingTheirGpuTimes()
    assert _milliseconds_arrived_with(awaiting, _a_batch(4, [(4, [1.5])])) == [1.5]
    assert _milliseconds_arrived_with(awaiting, _a_batch(5, [(4, [1.5])])) == [], "reported once"


def test_a_batch_handed_off_then_one_waited_on_are_each_timed_whichever_reply_carries_them():
    """Batch 0 is handed off and still running when batch 1 is waited on: the times of both may
    come with batch 1's reply, or batch 0's with a later one, and each is reported once."""
    in_one_reply = ocio_gpu.BatchesAwaitingTheirGpuTimes()
    assert _milliseconds_arrived_with(in_one_reply, _a_batch(0, [])) == []
    assert _milliseconds_arrived_with(in_one_reply, _a_batch(1, [(0, [0.5]), (1, [2.0])])) == [0.5, 2.0]

    the_earlier_later = ocio_gpu.BatchesAwaitingTheirGpuTimes()
    assert _milliseconds_arrived_with(the_earlier_later, _a_batch(0, [])) == []
    assert _milliseconds_arrived_with(the_earlier_later, _a_batch(1, [(1, [2.0])])) == [2.0]
    assert _milliseconds_arrived_with(the_earlier_later, _a_batch(2, [(0, [0.5])])) == [0.5]


def test_each_arrived_lists_gpu_times_are_answered_pass_by_pass_by_name():
    awaiting = ocio_gpu.BatchesAwaitingTheirGpuTimes()
    assert awaiting.gpu_times_of_each_pass_arrived_with(_a_batch(0, [])) == []
    assert awaiting.gpu_times_of_each_pass_arrived_with(_a_batch(1, [(0, [0.25, 0.5]), (7, [9.0])])) == [
        [("draw 0 of this batch", 0.25), ("draw 1 of this batch", 0.5)]
    ]


def test_batches_whose_times_never_arrive_are_awaited_at_most_a_bounded_number():
    awaiting = ocio_gpu.BatchesAwaitingTheirGpuTimes()
    for batch_number in range(100):
        _milliseconds_arrived_with(awaiting, _a_batch(batch_number, []))
    assert len(awaiting._awaiting) == ocio_gpu.MOST_BATCHES_AWAITING_THEIR_GPU_TIMES
