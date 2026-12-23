# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Color Grade draws only the passes whose controls move, carries each control into its pass's
live values, mixes a look by its strength, and hands a neutral picture on unchanged. These run
the node's body against a recording GPU; the GPU run is proven on the rig."""

from __future__ import annotations

import importlib
import struct
import sys
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import PyOpenColorIO as OCIO
import pytest

import tatolab.sdk
from tatolab.sdk import FrameProgramRefused, ocio_gpu

import core_nodes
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
    """Draws recorded together, each timed at 0.25 ms by name, their times arriving with the next
    list's reply as the engine's do."""

    def __init__(self, gpu: "RecordingGpu") -> None:
        self._gpu = gpu
        self._draws = gpu.draws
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

    def draw(self, kernel: RecordingKernel, name: "str | None" = None, **arguments: Any) -> None:
        self._pass_names.append(name or "draw")
        self._draws.append((kernel.label, arguments))


class FrameDropped(BaseException):
    """As the runtime's `FrameDroppedAtTheFramesInFlightBudget`, which is no `Exception`."""


class Selector:
    def __init__(self, name: str, candidates: "list[Any]") -> None:
        self.name = name
        self.candidates = candidates


class LiveBytes:
    def __init__(self, name: str, initial: bytes) -> None:
        self.name = name
        self.initial = initial


class RecordingGradeDeclaration:
    """The scope a `RecordingGradeProgram` is declared in, kept by the program once left
    normally."""

    #: What a draw names its import, its export and its extent by, until a frame says what each is.
    PICTURE, EXPORT, EXTENT = "the import", "the export", "the extent"

    def __init__(self, program: "RecordingGradeProgram", extent: "tuple[int, int]") -> None:
        self._program = program
        self.extent = extent
        self.imports: "list[tuple[str, str, str, list[str]]]" = []
        self.transients: "list[str]" = []
        self.selectors: "list[Selector]" = []
        self.live_bytes: "list[LiveBytes]" = []
        self.draws: "list[tuple[RecordingKernel, str, str | None, dict[str, Any]]]" = []

    def __enter__(self) -> "RecordingGradeDeclaration":
        return self

    def __exit__(self, exception_type: Any, *_: Any) -> bool:
        if exception_type is None:
            self._program.keep(self)
        return False

    def imported(self, name: str, kind: str, texture_format: str, usage: "list[str]") -> str:
        self.imports.append((name, kind, texture_format, usage))
        return self.PICTURE

    def transient_of_the_extent(self, name: str, texture_format: str, usage: "list[str]") -> str:
        assert (texture_format, usage) == (
            color_grade.BETWEEN_PASSES_FORMAT,
            ["render_attachment", "texture_binding"],
        )
        self.transients.append(name)
        return name

    def export_of_the_extent(self, ring: "NamingTextureRing") -> str:
        self.ring = ring
        return self.EXPORT

    def of_the_extent(self) -> str:
        return self.EXTENT

    def selector(self, name: str, candidates: "list[Any]") -> Selector:
        self.selectors.append(Selector(name, candidates))
        return self.selectors[-1]

    def per_frame_bytes(self, name: str, initial: bytes) -> LiveBytes:
        self.live_bytes.append(LiveBytes(name, initial))
        return self.live_bytes[-1]

    def draw(self, kernel: RecordingKernel, name: str, enabled_by: "str | None" = None, **arguments: Any) -> None:
        self.draws.append((kernel, name, enabled_by, arguments))


class RecordingGradeFrame:
    """One frame of a `RecordingGradeProgram`, refused or dropped as its program is told to. What
    it does not set holds what the frame before left, as the engine holds it."""

    def __init__(self, program: "RecordingGradeProgram") -> None:
        self._program = program
        self._declaration = program.declarations[-1]
        self._extent = program.declarations[-1].extent
        self._picture: "str | None" = None
        self._read: "str | None" = None
        self.gpu_times_of_completed_ticks: "list[SimpleNamespace]" = []

    def __enter__(self) -> "RecordingGradeFrame":
        return self

    def __exit__(self, exception_type: Any, *_: Any) -> bool:
        if exception_type is None:
            self._run()
        return False

    def set_extent(self, width: int, height: int) -> None:
        self._extent = (width, height)

    def import_frame(self, imported: str, frame: str) -> None:
        assert imported == RecordingGradeDeclaration.PICTURE
        self._picture = frame

    def enable(self, flag: str, enabled: bool = True) -> None:
        assert flag in [enabled_by for _, _, enabled_by, _ in self._declaration.draws]
        self._program.enabled[flag] = enabled

    def set(self, value: LiveBytes, data: bytes) -> None:
        assert value in self._declaration.live_bytes and len(data) == len(value.initial)
        self._program.held[value] = data

    def choose(self, selector: Selector, candidate: Any) -> None:
        assert selector in self._declaration.selectors and candidate in selector.candidates
        self._program.held[selector] = candidate

    def surface_id_read_by(self, imported: str) -> "str | None":
        assert imported == RecordingGradeDeclaration.PICTURE
        return self._read

    def _run(self) -> None:
        program = self._program
        raised, program.raises_next = program.raises_next, None
        if raised is not None:
            raise raised
        assert self._picture is not None, "an import holds for one frame, so each names its picture"
        self._read = self._picture
        unfinished, awaited = program.still_written_by_the_gpu, program.picture_awaited
        program.picture_awaited = None
        if self._picture in unfinished and program.picture_read_last is not None:
            if awaited is None or awaited in unfinished:
                self._read = program.picture_read_last
                program.picture_awaited = awaited or self._picture
            else:
                self._read, program.picture_awaited = awaited, self._picture
        program.picture_read_last = self._read
        width, height = self._extent
        program.exported_texture = self._declaration.ring.next_texture_for_this_frame(None, width, height)
        this_frames = {
            RecordingGradeDeclaration.PICTURE: self._read,
            RecordingGradeDeclaration.EXPORT: program.exported_texture,
            RecordingGradeDeclaration.EXTENT: self._extent,
            **{name: f"{name}-{width}x{height}" for name in self._declaration.transients},
        }

        def named_now(value: Any) -> Any:
            if isinstance(value, Selector):
                value = program.held.get(value, value.candidates[0])
            if isinstance(value, LiveBytes):
                return program.held.get(value, value.initial)
            return this_frames.get(value, value) if isinstance(value, str) else value

        drawn: "list[tuple[str, float]]" = []
        for kernel, name, enabled_by, arguments in self._declaration.draws:
            if enabled_by is not None and not program.enabled.get(enabled_by, True):
                continue
            bindings = {binding: named_now(bound) for binding, bound in arguments["bindings"].items()}
            targets = [named_now(target) for target in arguments["color_targets"]]
            assert not set(targets) & {bound for bound in bindings.values() if isinstance(bound, str)}, (
                f"{kernel.label} samples the texture it draws into"
            )
            kernel.draw(
                **{
                    **arguments,
                    "bindings": bindings,
                    "color_targets": targets,
                    "extent": named_now(arguments["extent"]),
                    "push_constants": named_now(arguments.get("push_constants")),
                }
            )
            drawn.append((name, 0.25))
        self.gpu_times_of_completed_ticks = program.times_no_answer_carried
        program.times_no_answer_carried = [SimpleNamespace(gpu_time_of_each_pass=drawn)]


class RecordingGradeProgram:
    """A frame program that draws each frame as its last declaration says, the GPU times of a
    frame arriving with the next one's answer as the engine's do. A picture in
    `still_written_by_the_gpu` is not read where the declaration read one before it: the frame
    reads the one awaited since, once the GPU finished it, or else the one read last, as the
    engine reads one of a node on another rate."""

    def __init__(self) -> None:
        self.declarations: "list[RecordingGradeDeclaration]" = []
        self.held: "dict[Any, Any]" = {}
        self.enabled: "dict[str, bool]" = {}
        self.raises_next: "BaseException | None" = None
        self.times_no_answer_carried: "list[SimpleNamespace]" = []
        self.exported_texture: "str | None" = None
        self.still_written_by_the_gpu: "set[str]" = set()
        self.picture_read_last: "str | None" = None
        self.picture_awaited: "str | None" = None

    def keep(self, declaration: RecordingGradeDeclaration) -> None:
        self.declarations.append(declaration)
        self.held, self.enabled, self.picture_read_last, self.picture_awaited = {}, {}, None, None

    def declare(self, extent: "tuple[int, int]") -> RecordingGradeDeclaration:
        return RecordingGradeDeclaration(self, extent)

    def frame(self) -> RecordingGradeFrame:
        return RecordingGradeFrame(self)

    def exported(self, ring: "NamingTextureRing") -> "str | None":
        assert ring is self.declarations[-1].ring
        return self.exported_texture


class RecordingGpu:
    def __init__(self) -> None:
        self.draws: "list[tuple[str, dict[str, Any]]]" = []
        self.grade_program = RecordingGradeProgram()
        self.acquired: "list[HostTexture]" = []
        self.batches = 0
        self.times_no_reply_carried: "list[SimpleNamespace]" = []

    def pass_list(self) -> RecordingPassList:
        self.batches += 1
        return RecordingPassList(self)

    def frame_program(self, name: str) -> Any:
        assert name == "color-grade"
        return self.grade_program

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
    """A ring whose textures are named by their size."""

    def __init__(self, texture_format: str, usage: list[str], depth: int = 2) -> None:
        del usage, depth
        self.texture_format = texture_format

    def next_texture_for_this_frame(self, gpu: Any, width: int, height: int) -> str:
        del gpu
        return f"output-{width}x{height}"


class BuiltAtFirstRead:
    """A computed value built when a frame first reads it, after the test has set its inputs, and
    again once told to."""

    def __init__(self, build: Any) -> None:
        self._build = build
        self._value: Any = None

    def get(self) -> Any:
        if self._value is None:
            self._value = self._build()
        return self._value

    def build_again(self) -> None:
        if self._value is not None:
            self._value.close()
        self._value = None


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
    looks: "list[BuiltAtFirstRead]" = []

    def the_look_computed(build: Any) -> BuiltAtFirstRead:
        looks.append(BuiltAtFirstRead(build))
        return looks[-1]

    monkeypatch.setattr(color_grade, "computed", the_look_computed)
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

    def one_frame(
        surface_id: str = "camera-1",
        size: "tuple[int, int]" = (64, 36),
        timestamp_ns: int = 7,
        color: str = "srgb",
    ) -> None:
        video.next_frame = SimpleNamespace(
            surface_id=surface_id, width=size[0], height=size[1], timestamp_ns=timestamp_ns, color=color
        )
        one_run()

    def one_run() -> None:
        """A run with no picture of its own waiting, but for the one `one_frame` sets."""
        each_frame(SimpleNamespace(gpu_limited_access=gpu, report_timing=lambda name, ms: timings.append((name, ms))))

    return SimpleNamespace(
        one_frame=one_frame,
        one_run=one_run,
        gpu=gpu,
        program=gpu.grade_program,
        controls=controls,
        look=look,
        rebuild_the_look=lambda: looks[0].build_again(),
        graded=graded,
        timings=timings,
    )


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
        ("color-grade-hand-on", "camera-1", "output-64x36")
    ]
    assert running_node.graded.writes == [(("output-64x36", "srgb"), 7)]


def test_the_first_pass_samples_the_picture_itself_and_the_node_copies_nothing(running_node):
    """The import takes a pixel buffer, as a shader node writes one, or a texture.

    Mental-revert: land the picture in a texture of the node's first, and a pass list runs ahead
    of the program."""
    running_node.controls["exposure"].value = 1.0
    running_node.one_frame()

    (_, first_picture, _), _ = drawn(running_node)
    assert first_picture == "camera-1"
    assert running_node.gpu.batches == 0
    (declaration,) = running_node.program.declarations
    assert declaration.imports == [("picture", "texture", "rgba8_unorm", ["texture_binding"])]


def test_a_moved_primary_control_draws_only_the_primary_pass(running_node):
    running_node.controls["exposure"].value = 1.0
    running_node.one_frame()

    labels = [label for label, _, _ in drawn(running_node)]
    assert labels == ["color-grade-primary", "color-grade-hand-on"]
    (_, primary_picture, between), (_, handed_on, _) = drawn(running_node)
    assert primary_picture == "camera-1" and handed_on == between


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
        assert picture == target, "each pass reads what the one before it drew"
    first, second = (f"{name}-64x36" for name in color_grade.BETWEEN_PASSES)
    assert [target for _, _, target in steps[:3]] == [first, second, first], (
        "the passes draw in turn into the two textures the engine holds between them"
    )
    assert running_node.gpu.batches == 0, "the frame's passes are all the program's"
    assert running_node.timings == [], "a frame's GPU times arrive with a later one's answer"
    running_node.one_frame()
    assert running_node.timings == [("grade", pytest.approx(1.0))], "the first frame's four draws"
    _, look_draw = frame_draws(running_node)[2]
    assert struct.unpack_from("<f", look_draw["push_constants"], len(look_draw["push_constants"]) - 4)[0] == pytest.approx(0.4)


@pytest.mark.parametrize("look_drawn", [False, True])
@pytest.mark.parametrize("tone_drawn", [False, True])
@pytest.mark.parametrize("primary_drawn", [False, True])
def test_every_combination_of_passes_reads_the_picture_as_the_last_pass_left_it(
    running_node, primary_drawn: bool, tone_drawn: bool, look_drawn: bool
):
    """Each combination follows a frame that drew every pass, so what that frame chose is held.

    Mental-revert: leave out the choice of what a pass reads, or of what the look draws into, and
    a combination reads a texture no pass of its frame drew, or samples its own target."""
    running_node.look.value = SimpleNamespace(asset="look-asset", from_project=None)
    running_node.controls["exposure"].value = 1.0
    running_node.controls["midtones"].value = 1.5
    running_node.one_frame()
    drawn_by_the_frame_before = len(frame_draws(running_node))
    assert drawn_by_the_frame_before == 4

    running_node.controls["exposure"].value = 1.0 if primary_drawn else 0.0
    running_node.controls["midtones"].value = 1.5 if tone_drawn else 1.0
    running_node.controls["look_strength"].value = 0.5 if look_drawn else 0.0
    running_node.one_frame("camera-2")

    steps = drawn(running_node)[drawn_by_the_frame_before:]
    assert [label for label, _, _ in steps] == [
        *(["color-grade-primary"] if primary_drawn else []),
        *(["color-grade-tone"] if tone_drawn else []),
        *(["color-grade-look"] if look_drawn else []),
        "color-grade-hand-on",
    ]
    assert steps[0][1] == "camera-2"
    for (_, _, target), (_, picture, _) in zip(steps, steps[1:]):
        assert picture == target
    assert steps[-1][2] == "output-64x36"
    assert len(running_node.program.declarations) == 1


def test_its_program_is_declared_once_whatever_the_picture_its_size_or_the_settings(running_node):
    """Mental-revert: declare the program in every frame, or have its textures fixed at the first
    picture's size, and the count of declarations or the resized frame differs."""
    running_node.one_frame("camera-1")
    running_node.controls["exposure"].value = 1.0
    running_node.one_frame("camera-2")
    running_node.one_frame("camera-3", size=(32, 18))

    assert len(running_node.program.declarations) == 1
    assert [written[0] for written, _ in running_node.graded.writes] == [
        "output-64x36",
        "output-64x36",
        "output-32x18",
    ]
    (_, primary_draw), _ = frame_draws(running_node)[-2:]
    assert primary_draw["extent"] == (32, 18)
    assert primary_draw["color_targets"] == [f"{color_grade.BETWEEN_PASSES[0]}-32x18"]


def test_its_program_is_declared_again_for_another_look(running_node):
    """Mental-revert: remember only that the program was declared, and a look chosen later is
    never drawn, or one taken away is drawn through tables already released."""
    running_node.one_frame()
    running_node.look.value = SimpleNamespace(asset="look-asset", from_project=None)
    running_node.rebuild_the_look()
    running_node.one_frame()
    running_node.one_frame()
    running_node.look.value = None
    running_node.rebuild_the_look()
    running_node.one_frame()

    assert [label for label, _, _ in drawn(running_node)] == [
        "color-grade-hand-on",
        "color-grade-look",
        "color-grade-hand-on",
        "color-grade-look",
        "color-grade-hand-on",
        "color-grade-hand-on",
    ]
    assert len(running_node.program.declarations) == 3


def test_a_refused_frame_has_its_program_declared_again_and_a_dropped_one_is_named_again(running_node):
    """Mental-revert: keep the declaration on a refusal, and a program the engine invalidated is
    refused for good; forget a dropped frame's picture, and the last picture before the source
    stops is never handed on."""
    running_node.one_frame("camera-1", timestamp_ns=100)
    running_node.program.raises_next = FrameDropped("two frames are on the GPU")
    with pytest.raises(FrameDropped):
        running_node.one_frame("camera-2", timestamp_ns=200)
    running_node.one_run()
    assert len(running_node.program.declarations) == 1
    assert [timestamp for _, timestamp in running_node.graded.writes] == [100, 200]

    running_node.program.raises_next = FrameProgramRefused("color-grade", "a surface it reads was released")
    with pytest.raises(FrameProgramRefused):
        running_node.one_frame("camera-3", timestamp_ns=300)
    running_node.one_run()
    running_node.one_frame("camera-4", timestamp_ns=400)
    assert len(running_node.program.declarations) == 2
    assert [timestamp for _, timestamp in running_node.graded.writes] == [100, 200, 400]


def test_a_picture_the_program_cannot_take_is_not_named_again(running_node):
    """Mental-revert: forget the picture on a refusal of the program only, and the run after it,
    with nothing newer, fails on the same picture."""
    running_node.program.raises_next = ValueError("camera-1 is not a pooled frame")
    with pytest.raises(ValueError):
        running_node.one_frame("camera-1")
    running_node.one_run()

    assert running_node.graded.writes == []
    running_node.one_frame("camera-2")
    assert len(running_node.graded.writes) == 1


def test_a_picture_the_gpu_still_writes_goes_out_in_the_next_run_and_the_one_before_it_not_again(running_node):
    """Mental-revert: hand on the picture before again, and two go out as of 100, which an encoder
    sends as two frames of one time; do not name a skipped picture again, and it is never graded."""
    running_node.one_frame("camera-1", timestamp_ns=100, color="srgb")
    running_node.program.still_written_by_the_gpu = {"camera-2"}
    running_node.one_frame("camera-2", timestamp_ns=200, color="bt709")
    running_node.program.still_written_by_the_gpu = set()
    running_node.one_run()
    running_node.one_run()

    assert [picture for _, picture, _ in drawn(running_node)] == ["camera-1", "camera-1", "camera-2"]
    assert [(color, timestamp) for (_, color), timestamp in running_node.graded.writes] == [
        ("srgb", 100),
        ("bt709", 200),
    ]


def test_a_newer_picture_takes_the_place_of_one_the_gpu_had_yet_to_finish(running_node):
    """Mental-revert: name the skipped picture ahead of a newer one, and the third waits a run."""
    running_node.one_frame("camera-1", timestamp_ns=100)
    running_node.program.still_written_by_the_gpu = {"camera-2"}
    running_node.one_frame("camera-2", timestamp_ns=200)
    running_node.one_frame("camera-3", timestamp_ns=300)
    running_node.one_run()

    assert [timestamp for _, timestamp in running_node.graded.writes] == [100, 300]


def test_a_picture_read_late_goes_out_with_its_own_time_and_color(running_node):
    """`camera-2` is read by the frame that names `camera-3`.

    Mental-revert: write with the time or color of the picture named, and `camera-2` goes out as
    `camera-3`."""
    running_node.one_frame("camera-1", timestamp_ns=100, color="srgb")
    running_node.program.still_written_by_the_gpu = {"camera-2"}
    running_node.one_frame("camera-2", timestamp_ns=200, color="bt709")
    running_node.program.still_written_by_the_gpu = {"camera-3"}
    running_node.one_frame("camera-3", timestamp_ns=300, color="srgb")
    running_node.program.still_written_by_the_gpu = set()
    running_node.one_run()

    assert [(color, timestamp) for (_, color), timestamp in running_node.graded.writes] == [
        ("srgb", 100),
        ("bt709", 200),
        ("srgb", 300),
    ]


def test_it_imports_on_an_sdk_with_no_class_for_a_refused_program(monkeypatch: pytest.MonkeyPatch):
    """The SDK is in the project's venv and may be older than the nodes.

    Mental-revert: import `FrameProgramRefused` from `tatolab.sdk`, and the node cannot be imported
    there."""
    monkeypatch.delattr(tatolab.sdk, "FrameProgramRefused")
    for name in ("_pictures_named_for_one_import", "color_grade"):
        module = importlib.import_module(f"core_nodes.{name}")
        # Both put back as they were once the test is done.
        monkeypatch.setattr(core_nodes, name, module)
        monkeypatch.delitem(sys.modules, module.__name__)

    imported = importlib.import_module("core_nodes.color_grade")

    assert imported is not color_grade
    assert imported.ColorGrade is not None
    assert imported.FrameProgramRefused is RuntimeError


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
