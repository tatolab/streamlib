# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Color Grade draws only the passes whose controls move, carries each control into its pass's
live values, mixes a look by its strength, and hands a neutral picture on unchanged. These run
the node's body against a recording GPU; the GPU run is proven on the rig."""

from __future__ import annotations

import struct
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import PyOpenColorIO as OCIO
import pytest

from tatolab.sdk import ocio_gpu

from core_nodes import color_grade
from core_nodes.color_grade import ColorGrade, GradeControls, white_balance_gains


def test_neutral_white_balance_leaves_every_channel():
    assert white_balance_gains(0.0, 0.0) == (1.0, 1.0, 1.0)


@pytest.mark.parametrize(("temperature", "tint"), [(1.0, 0.0), (-0.6, 0.3), (0.2, -1.0)])
def test_white_balance_keeps_a_grays_brightness(temperature: float, tint: float):
    red, green, blue = white_balance_gains(temperature, tint)
    assert 0.2126 * red + 0.7152 * green + 0.0722 * blue == pytest.approx(1.0)


def test_warmer_raises_red_over_blue_and_magenta_lowers_green():
    red, green, blue = white_balance_gains(0.5, 0.0)
    assert red > 1.0 > blue
    assert white_balance_gains(0.0, 0.5)[1] < 1.0


@pytest.mark.parametrize("transform", [color_grade.primary_transform, color_grade.tone_transform])
def test_each_grade_pass_fits_its_live_values_in_push_constants(transform):
    description = ocio_gpu.shader_description(OCIO.Config.CreateRaw(), transform())
    shader = ocio_gpu.shader_of(description.getShaderText())
    assert 0 < shader.push_constant_size <= ocio_gpu.MOST_LIVE_VALUE_BYTES


def an_8_bit_ramp() -> numpy.ndarray:
    levels = numpy.arange(256, dtype=numpy.float32) / 255.0
    return numpy.stack([levels, levels[::-1], numpy.roll(levels, 85), numpy.ones(256, numpy.float32)], axis=-1)


@pytest.mark.parametrize("transform", [color_grade.primary_transform, color_grade.tone_transform])
def test_each_grade_pass_at_neutral_returns_every_8_bit_level(transform):
    pixels = an_8_bit_ramp()
    OCIO.Config.CreateRaw().getProcessor(transform()).getDefaultCPUProcessor().applyRGBA(pixels)
    assert numpy.array_equal(numpy.rint(pixels * 255.0), numpy.rint(an_8_bit_ramp() * 255.0))


def test_a_shader_with_strength_mixes_the_picture_by_a_live_value(tmp_path: Path):
    description = ocio_gpu.shader_description(
        OCIO.Config.CreateRaw(), color_grade.look_transform(str(a_cube_file(tmp_path)))
    )
    shader = ocio_gpu.shader_of(description.getShaderText(), with_strength=True)
    assert "lerp(picture, ocio_transform(picture), ocio_live.ocio_strength)" in shader.fragment_source
    (strength,) = [value for value in shader.live_values if value.name == ocio_gpu.STRENGTH_LIVE_VALUE]
    packed = ocio_gpu.pack_live_values(shader, dict(description.getUniforms()), strength=0.25)
    assert struct.unpack_from("<f", packed, strength.offset)[0] == 0.25
    clamped = ocio_gpu.pack_live_values(shader, dict(description.getUniforms()), strength=3.0)
    assert struct.unpack_from("<f", clamped, strength.offset)[0] == 1.0


@pytest.mark.parametrize("control", sorted(color_grade.CONTROL_RANGES))
@pytest.mark.parametrize("end", [0, 1])
def test_each_control_at_either_end_of_its_range_is_accepted_and_moves_the_picture(control: str, end: int):
    if control == "look_strength":
        pytest.skip("the look's strength is a mix the node clamps, not an OCIO value")
    value = color_grade.CONTROL_RANGES[control][end]
    controls = GradeControls(**{control: value})
    raw = OCIO.Config.CreateRaw()
    pixels = an_8_bit_ramp()
    if not controls.primary_is_neutral:
        processor = raw.getProcessor(color_grade.primary_transform()).getDefaultCPUProcessor()
        color_grade.set_primary_values(SimpleNamespace(dynamic_property=processor.getDynamicProperty), controls)
    else:
        processor = raw.getProcessor(color_grade.tone_transform()).getDefaultCPUProcessor()
        color_grade.set_tone_values(SimpleNamespace(dynamic_property=processor.getDynamicProperty), controls)
    processor.applyRGBA(pixels)
    assert not numpy.allclose(pixels, an_8_bit_ramp(), atol=1.0 / 255.0), f"{control} at {value} leaves the picture"


def test_a_wired_value_past_a_controls_range_is_held_to_it(running_node):
    running_node.controls["gamma"].value = -1.0
    running_node.controls["shadows"].value = 5.0
    running_node.one_frame()

    assert [label for label, _, _ in drawn(running_node)] == [
        "color-grade-primary",
        "color-grade-tone",
        "color-grade-hand-on",
    ]
    assert GradeControls.within_range(gamma=-1.0, shadows=5.0) == GradeControls(
        gamma=color_grade.CONTROL_RANGES["gamma"][0], shadows=color_grade.CONTROL_RANGES["shadows"][1]
    )


def test_neutral_controls_are_neutral_and_any_moved_one_is_not():
    assert GradeControls().primary_is_neutral and GradeControls().tone_is_neutral
    assert not GradeControls(tint=0.1).primary_is_neutral
    assert GradeControls(tint=0.1).tone_is_neutral
    assert not GradeControls(midtones=1.2).tone_is_neutral


def a_cube_file(folder: Path, size: int = 5) -> Path:
    """A 3D LUT that swaps red and blue."""
    lines = [f"LUT_3D_SIZE {size}"]
    for blue in range(size):
        for green in range(size):
            for red in range(size):
                lines.append(f"{blue / (size - 1)} {green / (size - 1)} {red / (size - 1)}")
    cube = folder / "swap.cube"
    cube.write_text("\n".join(lines) + "\n")
    return cube


class RecordingKernel:
    def __init__(self, label: str, draws: "list[tuple[str, dict[str, Any]]]") -> None:
        self.label = label
        self._draws = draws

    def draw(self, **arguments: Any) -> None:
        self._draws.append((self.label, arguments))


class HostTexture:
    """A texture a lookup table is written into, held in host memory."""

    def __init__(self, name: str, width: int, height: int) -> None:
        self.name = name
        self.pixels = numpy.zeros((height, width, 4), dtype=numpy.float16)
        self.closed = False

    def lock(self, read_only: bool) -> None:
        del read_only

    def unlock(self) -> None:
        pass

    def as_numpy(self) -> numpy.ndarray:
        return self.pixels

    def close(self) -> None:
        self.closed = True

    def __repr__(self) -> str:
        return self.name


class RecordingPassList:
    """A frame's passes recorded together, each timed at 0.25 ms by name, its times arriving with
    the next list's reply as the engine's do."""

    def __init__(self, gpu: "RecordingGpu") -> None:
        self._gpu = gpu
        self._draws = gpu.draws
        self._copies = gpu.copies
        self._pass_names: "list[str]" = []
        self.batch_number: "int | None" = None
        self.gpu_times_of_completed_batches: "list[SimpleNamespace]" = []

    def __enter__(self) -> "RecordingPassList":
        return self

    def __exit__(self, *_: Any) -> bool:
        self.batch_number = self._gpu.batches
        self.gpu_times_of_completed_batches, self._gpu.times_no_reply_carried = (
            self._gpu.times_no_reply_carried,
            [
                SimpleNamespace(
                    batch_number=self.batch_number,
                    gpu_time_of_each_pass=[(name, 0.25) for name in self._pass_names],
                    gpu_execution_ms=0.25 * len(self._pass_names),
                )
            ],
        )
        return False

    def copy(self, source: Any, destination: Any, name: "str | None" = None) -> None:
        assert not self._draws[self._gpu.draws_before_this_list :], "the copy is added ahead of the draws"
        self._pass_names.append(name or "copy")
        self._copies.append((source, destination))

    def draw(self, kernel: RecordingKernel, name: "str | None" = None, **arguments: Any) -> None:
        self._pass_names.append(name or "draw")
        self._draws.append((kernel.label, arguments))

    def transient(self, name: str, width: int, height: int, texture_format: str, usage: "list[str]") -> str:
        """The texture the engine holds under `name`: the landing, or one the passes draw into in
        turn."""
        if name == color_grade.LANDING:
            assert (texture_format, usage) == (color_grade.PICTURE_FORMAT, ["texture_binding"])
            return f"landed-{width}x{height}"
        assert name in color_grade.BETWEEN_PASSES
        assert (texture_format, usage) == (
            color_grade.BETWEEN_PASSES_FORMAT,
            ["render_attachment", "texture_binding"],
        )
        return f"{name}-{width}x{height}"

    def export(self, ring: "NamingTextureRing", width: int, height: int) -> str:
        self._exported = ring.next_texture_for_this_frame(None, width, height)
        return self._exported

    def exported(self, ring: "NamingTextureRing") -> str:
        del ring
        return self._exported


class RecordingGpu:
    def __init__(self) -> None:
        self.draws: "list[tuple[str, dict[str, Any]]]" = []
        self.copies: "list[tuple[Any, Any]]" = []
        self.draws_before_this_list = 0
        self.acquired: "list[HostTexture]" = []
        self.batches = 0
        self.times_no_reply_carried: "list[SimpleNamespace]" = []

    def pass_list(self) -> RecordingPassList:
        self.batches += 1
        self.draws_before_this_list = len(self.draws)
        return RecordingPassList(self)

    def create_graphics_kernel(self, **arguments: Any) -> RecordingKernel:
        return RecordingKernel(arguments["label"], self.draws)

    def acquire_texture(self, width: int, height: int, texture_format: str, usage: list[str], **_: Any) -> HostTexture:
        texture = HostTexture(f"{texture_format}-{len(self.acquired)}", width, height)
        self.acquired.append(texture)
        return texture


class ValueInput:
    def __init__(self, value: Any) -> None:
        self.value = value

    def get(self) -> Any:
        return self.value


class PictureInputPin:
    def __init__(self) -> None:
        self.next_frame: Any = None

    def read(self) -> Any:
        frame, self.next_frame = self.next_frame, None
        return frame


class RecordingOutputPin:
    def __init__(self) -> None:
        self.writes: "list[tuple[Any, int | None]]" = []

    def write(self, value: Any, timestamp_ns: "int | None" = None) -> None:
        self.writes.append((value, timestamp_ns))


class NamingTextureRing:
    """A ring whose textures are named by what they are for: drawn into, or only sampled."""

    def __init__(self, texture_format: str, usage: list[str], depth: int = 2) -> None:
        del depth
        self.texture_format = texture_format
        self._purpose = "output" if "render_attachment" in usage else "landed"

    def next_texture_for_this_frame(self, gpu: Any, width: int, height: int) -> str:
        del gpu
        return f"{self._purpose}-{width}x{height}"


class BuiltAtFirstRead:
    """A computed value built when a frame first reads it, after the test has set its inputs."""

    def __init__(self, build: Any) -> None:
        self._build = build
        self._value: Any = None

    def get(self) -> Any:
        if self._value is None:
            self._value = self._build()
        return self._value


CONTROL_NAMES = [
    "exposure",
    "temperature",
    "tint",
    "contrast",
    "saturation",
    "lift",
    "gamma",
    "gain",
    "shadows",
    "midtones",
    "highlights",
    "look_strength",
]


@pytest.fixture
def running_node(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> SimpleNamespace:
    """Color Grade's per-frame function, its body run with recording pins and GPU."""
    monkeypatch.setattr(color_grade, "NodeOutputTextureRing", NamingTextureRing)
    monkeypatch.setattr(color_grade, "computed", BuiltAtFirstRead)
    monkeypatch.setattr(color_grade.TextureToWrite, "of_texture", staticmethod(lambda texture, color: (texture, color)))
    gpu = RecordingGpu()
    neutral = GradeControls()
    controls = {name: ValueInput(getattr(neutral, name)) for name in CONTROL_NAMES}
    look = ValueInput(None)
    video = PictureInputPin()
    graded = RecordingOutputPin()
    cube = a_cube_file(tmp_path)
    each_frame = ColorGrade.__wrapped__(
        ctx=SimpleNamespace(gpu_full_access=gpu, asset_content_path=lambda asset, from_project=None: str(cube)),
        video=video,
        look=look,
        graded=graded,
        **controls,
    )

    timings: "list[tuple[str, float]]" = []

    def one_frame() -> None:
        video.next_frame = SimpleNamespace(surface_id="camera-1", width=64, height=36, timestamp_ns=7, color="srgb")
        each_frame(SimpleNamespace(gpu_limited_access=gpu, report_timing=lambda name, ms: timings.append((name, ms))))

    return SimpleNamespace(one_frame=one_frame, gpu=gpu, controls=controls, look=look, graded=graded, timings=timings)


def frame_draws(running_node: SimpleNamespace) -> "list[tuple[str, dict[str, Any]]]":
    """The frame's draws, leaving out a look's table drawn into its volume as it is built."""
    return [(label, arguments) for label, arguments in running_node.gpu.draws if not label.endswith("-volume-copy")]


def drawn(running_node: SimpleNamespace) -> "list[tuple[str, Any, Any]]":
    return [
        (label, arguments["bindings"].get(ocio_gpu.PICTURE_BINDING, arguments["bindings"].get("picture")), arguments["color_targets"][0])
        for label, arguments in frame_draws(running_node)
    ]


def test_a_neutral_grade_hands_the_picture_on_with_no_grading_pass(running_node):
    running_node.one_frame()

    assert [(label, str(picture), target) for label, picture, target in drawn(running_node)] == [
        ("color-grade-hand-on", "landed-64x36", "output-64x36")
    ]
    assert running_node.graded.writes == [(("output-64x36", "srgb"), 7)]


def test_the_picture_is_copied_into_a_texture_ahead_of_the_draws_that_sample_it(running_node):
    """A shader node writes its picture as a pixel buffer, which a draw cannot sample."""
    running_node.controls["exposure"].value = 1.0
    running_node.one_frame()

    assert running_node.gpu.copies == [("camera-1", "landed-64x36")]
    assert running_node.gpu.batches == 1
    (_, first_picture, _), _ = drawn(running_node)
    assert first_picture == "landed-64x36"


def test_a_moved_primary_control_draws_only_the_primary_pass(running_node):
    running_node.controls["exposure"].value = 1.0
    running_node.one_frame()

    labels = [label for label, _, _ in drawn(running_node)]
    assert labels == ["color-grade-primary", "color-grade-hand-on"]
    (_, primary_picture, between), (_, handed_on, _) = drawn(running_node)
    assert primary_picture == "landed-64x36" and handed_on is between


def test_every_pass_draws_in_turn_through_the_textures_between_passes(running_node):
    running_node.controls["saturation"].value = 0.5
    running_node.controls["highlights"].value = 0.8
    running_node.look.value = SimpleNamespace(asset="look-asset", from_project=None)
    running_node.controls["look_strength"].value = 0.4
    running_node.one_frame()

    steps = drawn(running_node)
    assert [label for label, _, _ in steps] == [
        "color-grade-primary",
        "color-grade-tone",
        "color-grade-look",
        "color-grade-hand-on",
    ]
    for (_, _, target), (_, picture, _) in zip(steps, steps[1:]):
        assert picture is target, "each pass reads what the one before it drew"
    first, second = (f"{name}-64x36" for name in color_grade.BETWEEN_PASSES)
    assert [target for _, _, target in steps[:3]] == [first, second, first], (
        "the passes draw in turn into the two textures the engine holds between them"
    )
    assert running_node.gpu.batches == 1, "the frame's passes go to the GPU as one list"
    assert running_node.timings == [], "a frame's GPU times arrive with a later list"
    running_node.one_frame()
    assert running_node.timings == [
        ("landing copy", pytest.approx(0.25)),
        ("grade", pytest.approx(1.0)),
    ], "the first frame's copy, then its four draws"
    _, look_draw = frame_draws(running_node)[2]
    assert struct.unpack_from("<f", look_draw["push_constants"], len(look_draw["push_constants"]) - 4)[0] == pytest.approx(0.4)


def test_a_look_at_no_strength_is_not_drawn(running_node):
    running_node.look.value = SimpleNamespace(asset="look-asset", from_project=None)
    running_node.controls["look_strength"].value = 0.0
    running_node.one_frame()

    assert [label for label, _, _ in drawn(running_node)] == ["color-grade-hand-on"]


def test_each_control_reaches_its_passs_live_values(running_node):
    running_node.controls["temperature"].value = 0.5
    running_node.controls["saturation"].value = 0.25
    running_node.controls["midtones"].value = 1.5
    running_node.one_frame()

    (_, primary_draw), (_, tone_draw), _ = frame_draws(running_node)
    primary_shader = ocio_gpu.shader_of(
        ocio_gpu.shader_description(OCIO.Config.CreateRaw(), color_grade.primary_transform()).getShaderText()
    )
    offset_of = {value.name: value.offset for value in primary_shader.live_values}
    saturation = struct.unpack_from("<f", primary_draw["push_constants"], offset_of["ocio_grading_primary_saturation"])[0]
    assert saturation == pytest.approx(0.25)
    slope = struct.unpack_from("<3f", primary_draw["push_constants"], offset_of["ocio_grading_primary_slope"])
    red, green, blue = white_balance_gains(0.5, 0.0)
    assert slope == pytest.approx((red, green, blue), rel=1e-5)
    assert tone_draw["push_constants"] != b"\0" * len(tone_draw["push_constants"])


def test_every_grade_input_marks_the_value_that_leaves_the_picture_as_it_was():
    off = {
        port["name"]: port.get("pin_declaration", {}).get("annotations", {}).get("finish_off")
        for port in ColorGrade.__tatolab_node_input_ports__
    }
    neutral = GradeControls()
    for name in CONTROL_NAMES:
        expected = 0.0 if name == "look_strength" else getattr(neutral, name)
        assert off[name] == expected, f"{name} turns off at {off[name]}, not {expected}"
    assert off["video"] is None and off["look"] is None
