# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Depth Of Field declares its passes once, draws each picture with its own depth, and hands a picture
on in the format, color and time it came in."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

from tatolab.sdk import FrameProgramRefused

from core_nodes import depth_of_field
from core_nodes.depth_of_field import DepthOfField
from test_color_grade import NamingTextureRing, PictureInputPin, RecordingGpu, RecordingOutputPin, ValueInput
from test_motion_blur import COLOR, RecordingMotionBlurProgram


@pytest.fixture
def running_node(monkeypatch: pytest.MonkeyPatch) -> SimpleNamespace:
    monkeypatch.setattr(depth_of_field, "NodeOutputTextureRing", NamingTextureRing)
    monkeypatch.setattr(depth_of_field.TextureToWrite, "of_texture", staticmethod(lambda texture, color: (texture, color)))
    program, gpu = RecordingMotionBlurProgram(), RecordingGpu()
    gpu.frame_program = lambda name: {"depth of field": program}[name]
    pins = {name: PictureInputPin() for name in ("picture", "depth")}
    focused, blur, depth_in_focus = RecordingOutputPin(), ValueInput(0.05), ValueInput(0.25)
    each_frame = DepthOfField.__wrapped__(
        ctx=SimpleNamespace(gpu_full_access=gpu), **pins, blur=blur, depth_in_focus=depth_in_focus, focused=focused
    )

    def run(
        picture: "int | None" = None, depth: "int | None" = None, *, picture_format: str = "rgba16_float", height: int = 100
    ) -> None:
        for name, time, texture_format in (("picture", picture, picture_format), ("depth", depth, "r32_float")):
            if time is not None:
                pins[name].next_frame = SimpleNamespace(
                    surface_id=f"{name} {time}", width=2 * height, height=height, format=texture_format,
                    timestamp_ns=time, color=COLOR,
                )
        each_frame(SimpleNamespace(gpu_limited_access=gpu))

    return SimpleNamespace(run=run, program=program, focused=focused, blur=blur)


def the_lens(running_node: SimpleNamespace) -> "tuple[Any, ...]":
    return depth_of_field._SETTINGS.unpack(running_node.program.frames[-1].settings["lens"])


def times_written(running_node: SimpleNamespace) -> "list[int]":
    return [time for _, time in running_node.focused.writes]


def test_two_layers_are_gathered_at_half_the_size_and_laid_over_the_picture(running_node):
    running_node.run(1, 1)

    (declared,) = running_node.program.declarations
    assert [(label, arguments["extent"]) for label, arguments in declared.draws] == [
        ("depth-of-field-halved", 1),
        ("depth-of-field-blocks", 3),
        ("depth-of-field-tiles-5", 5),
        ("depth-of-field-around", 5),
        ("depth-of-field-gathered", 1),
        ("depth-of-field-filled", 1),
        ("depth-of-field-laid-over-rgba16_float", 0),
    ]
    for _, arguments in declared.draws[:-1]:
        assert {declared.shift_by_transient[target] for target in arguments["color_targets"]} == {arguments["extent"]}
    assert declared.draws[-1][1]["bindings"] == {
        "picture": "picture", "depth": "depth", "behind": "behind filled", "in_front": "in front filled",
    }
    assert the_lens(running_node) == (2.5, 0.25, 32.0, 0)
    assert running_node.focused.writes == [(("blurred in rgba16_float", COLOR), 1)]
    assert {arguments["name"] for _, arguments in declared.draws} == {"depth of field"}


def test_a_tall_picture_takes_larger_tiles_and_a_new_lens_declares_nothing(running_node):
    running_node.run(1, 1, height=2160)
    running_node.blur.value = 0.01
    running_node.run(2, 2, height=2160)

    (declared,) = running_node.program.declarations
    assert declared.draws[2][0] == "depth-of-field-tiles-6"
    assert the_lens(running_node)[2] == 64.0


def test_without_a_depth_or_a_blur_the_picture_is_drawn_as_it_came(running_node):
    running_node.run(1)
    assert the_lens(running_node)[0] == 0.0
    running_node.run(2, 2)
    running_node.blur.value = 0.0
    running_node.run(3)

    assert times_written(running_node) == [1, 2, 3]
    assert the_lens(running_node)[0] == 0.0
    without, _, sharp = running_node.program.declarations
    for declared in (without, sharp):
        ((label, arguments),) = declared.draws
        assert label == "depth-of-field-laid-over-rgba16_float"
        assert set(arguments["bindings"].values()) == {"picture"}


def test_a_picture_waits_for_its_own_depth(running_node):
    running_node.run(1, 1)
    running_node.run(2)
    assert times_written(running_node) == [1]
    running_node.run(None, 2)
    assert times_written(running_node) == [1, 2]
    assert running_node.program.frames[-1].named == {"picture": "picture 2", "depth": "depth 2"}


def test_the_gpu_waits_for_the_picture_and_its_depth_rather_than_read_another_s(running_node):
    running_node.run(1, 1)
    (frame,) = running_node.program.frames
    assert frame.waits_for == set(frame.named) == {"picture", "depth"}


def test_a_picture_drawn_from_another_frame_s_depth_is_not_handed_on_but_drawn_again(running_node):
    running_node.run(1, 1)
    running_node.program.reads_instead = {"depth": "depth 1"}
    running_node.run(2, 2)
    assert times_written(running_node) == [1]
    running_node.program.reads_instead = {}
    running_node.run()
    assert times_written(running_node) == [1, 2]


def test_an_8_bit_picture_leaves_as_one_and_is_read_as_srgb(running_node):
    running_node.run(1, 1, picture_format="rgba8_unorm")
    assert running_node.program.declarations[0].export_format == "rgba8_unorm"
    assert the_lens(running_node)[3] == 1


def test_a_refused_frame_is_not_named_again_and_the_program_is_declared_again(running_node):
    running_node.run(1, 1)
    running_node.program.raises_next = FrameProgramRefused("depth of field", "the depth is gone")
    with pytest.raises(FrameProgramRefused):
        running_node.run(2, 2)
    running_node.run()
    running_node.run(3, 3)
    assert times_written(running_node) == [1, 3]
    assert len(running_node.program.declarations) == 2


def test_a_picture_in_another_format_says_which_formats_it_takes(running_node):
    with pytest.raises(ValueError, match="rgba16_float or rgba8_unorm.*bgra8_unorm"):
        running_node.run(1, 1, picture_format="bgra8_unorm")


@pytest.mark.parametrize(
    "source",
    [
        pytest.param(depth_of_field.HALVED_SLANG, id="halved"),
        pytest.param(depth_of_field.largest_of_a_block_slang(2, 0, "-source.Load(int3(x, y, 0)).a"), id="blocks"),
        pytest.param(depth_of_field.largest_of_a_block_slang(3, 1, "source.Load(int3(x, y, 0)).r"), id="tiles"),
        pytest.param(depth_of_field.LARGEST_AROUND_SLANG, id="around"),
        pytest.param(depth_of_field.GATHERED_SLANG, id="gathered"),
        pytest.param(depth_of_field.FILLED_SLANG, id="filled"),
        pytest.param(depth_of_field.LAID_OVER_SLANG, id="laid-over"),
    ],
)
def test_each_shader_compiles(source: str, tmp_path: Path):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (tmp_path / "focus.slang").write_text(source)
    compiled = subprocess.run(
        [slangc, "focus.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "focus.spv"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert compiled.returncode == 0, compiled.stderr
