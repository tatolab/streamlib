# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Output transform takes a scene-linear picture to a display through a view of OCIO's ACES
studio config: its shader is OCIO's, built off the frame for the color space the picture names,
and nothing is handed on until it is ready."""

from __future__ import annotations

import importlib
import sys
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import PyOpenColorIO as OCIO
import pytest

import tatolab.sdk
from tatolab.sdk.color_config import STUDIO_CONFIG

from tatolab.sdk import FrameProgramRefused, ocio_gpu
from tatolab.sdk._node_declaration import NODE_DECLARATION_INPUT_PORTS_STAMP

import core_nodes
from core_nodes import color_grade, output_transform
from core_nodes.output_transform import DEFAULT_DISPLAY, DEFAULT_VIEW, OutputTransform, display_view_transform
from test_color_grade import (
    NamingTextureRing,
    PictureInputPin,
    RecordingGpu,
    RecordingKernel,
    RecordingOutputPin,
    ValueInput,
    a_cube_file,
)


class Request:
    """A graphics kernel asked for off the frame, built when the test says so."""

    def __init__(self, arguments: "dict[str, Any]", draws: "list[tuple[str, dict[str, Any]]]") -> None:
        self.arguments = arguments
        self.state = "building"
        self.refusal: "str | None" = None
        self._kernel = RecordingKernel(arguments["label"], draws)

    def kernel(self) -> RecordingKernel:
        assert self.state == "ready"
        return self._kernel


class FrameDropped(BaseException):
    """As the runtime's `FrameDroppedAtTheFramesInFlightBudget`, which is no `Exception`."""


class RecordingDeclaration:
    """The scope a `RecordingProgram` is declared in, kept by the program once left normally."""

    #: What a draw names its import, its export and its extent by, until a frame says what each is.
    PICTURE, EXPORT, EXTENT = "the import", "the export", "the extent"

    def __init__(self, program: "RecordingProgram", extent: "tuple[int, int]") -> None:
        self._program = program
        self.extent = extent
        self.imports: "list[tuple[str, str, str, list[str]]]" = []
        self.draws: "list[tuple[RecordingKernel, dict[str, Any]]]" = []

    def __enter__(self) -> "RecordingDeclaration":
        return self

    def __exit__(self, exception_type: Any, *_: Any) -> bool:
        if exception_type is None:
            self._program.declarations.append(self)
            self._program.picture_read_last = None
        return False

    def imported(self, name: str, kind: str, texture_format: str, usage: "list[str]") -> str:
        self.imports.append((name, kind, texture_format, usage))
        return self.PICTURE

    def export_of_the_extent(self, ring: NamingTextureRing) -> str:
        self.ring = ring
        return self.EXPORT

    def of_the_extent(self) -> str:
        return self.EXTENT

    def draw(self, kernel: RecordingKernel, **arguments: Any) -> None:
        self.draws.append((kernel, arguments))


class RecordingFrame:
    """One frame of a `RecordingProgram`, refused or dropped as its program is told to."""

    def __init__(self, program: "RecordingProgram") -> None:
        self._program = program
        self._extent = program.declarations[-1].extent
        self._picture: "str | None" = None
        self._read: "str | None" = None
        self.gpu_times_of_completed_ticks: "list[SimpleNamespace]" = []

    def __enter__(self) -> "RecordingFrame":
        return self

    def __exit__(self, exception_type: Any, *_: Any) -> bool:
        if exception_type is None:
            self._run()
        return False

    def set_extent(self, width: int, height: int) -> None:
        self._extent = (width, height)

    def import_frame(self, imported: str, frame: str) -> None:
        assert imported == RecordingDeclaration.PICTURE
        self._picture = frame

    def surface_id_read_by(self, imported: str) -> "str | None":
        assert imported == RecordingDeclaration.PICTURE
        return self._read

    def _run(self) -> None:
        program = self._program
        raised, program.raises_next = program.raises_next, None
        if raised is not None:
            raise raised
        assert self._picture is not None, "an import holds for one frame, so each names its picture"
        self._read = self._picture
        if self._picture in program.still_written_by_the_gpu and program.picture_read_last is not None:
            self._read = program.picture_read_last
        program.picture_read_last = self._read
        declaration = program.declarations[-1]
        program.exported_texture = declaration.ring.next_texture_for_this_frame(None, *self._extent)
        this_frames = {
            RecordingDeclaration.PICTURE: self._read,
            RecordingDeclaration.EXPORT: program.exported_texture,
        }
        for kernel, arguments in declaration.draws:
            assert arguments["extent"] == RecordingDeclaration.EXTENT, "a resize declares nothing again"
            kernel.draw(
                **{
                    **arguments,
                    "bindings": {
                        name: this_frames.get(bound, bound) if isinstance(bound, str) else bound
                        for name, bound in arguments["bindings"].items()
                    },
                    "color_targets": [this_frames[target] for target in arguments["color_targets"]],
                    "extent": self._extent,
                }
            )
        self.gpu_times_of_completed_ticks = program.times_no_answer_carried
        program.times_no_answer_carried = [
            SimpleNamespace(gpu_time_of_each_pass=[("a draw", 0.25) for _ in declaration.draws])
        ]


class RecordingProgram:
    """A frame program that draws each frame's picture as its last declaration says, the GPU
    times of a frame arriving with the next one's answer as the engine's do. A picture in
    `still_written_by_the_gpu` is not read where the declaration read one before it, which is
    read instead, as the engine reads one of a node on another rate."""

    def __init__(self) -> None:
        self.declarations: "list[RecordingDeclaration]" = []
        self.raises_next: "BaseException | None" = None
        self.times_no_answer_carried: "list[SimpleNamespace]" = []
        self.exported_texture: "str | None" = None
        self.still_written_by_the_gpu: "set[str]" = set()
        self.picture_read_last: "str | None" = None

    def declare(self, extent: "tuple[int, int]") -> RecordingDeclaration:
        return RecordingDeclaration(self, extent)

    def frame(self) -> RecordingFrame:
        return RecordingFrame(self)

    def exported(self, ring: NamingTextureRing) -> "str | None":
        assert ring is self.declarations[-1].ring
        return self.exported_texture


class DrawnInto:
    """A texture handed on, as `TextureToWrite.of_texture` reads one."""

    surface_id, format = "drawn-into", "rgba8_unorm"

    def __init__(self, width: int, height: int) -> None:
        self.width, self.height = width, height


class RequestingGpu(RecordingGpu):
    def __init__(self) -> None:
        super().__init__()
        self.requests: "list[Request]" = []
        self.programs: "dict[str, RecordingProgram]" = {}

    def frame_program(self, name: str) -> RecordingProgram:
        return self.programs.setdefault(name, RecordingProgram())

    def request_graphics_kernel(self, **arguments: Any) -> Request:
        request = Request(arguments, self.draws)
        self.requests.append(request)
        return request

    def build_them_all(self) -> None:
        for request in self.requests:
            request.state = "ready"


@pytest.fixture
def running_node(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> SimpleNamespace:
    monkeypatch.setattr(output_transform, "NodeOutputTextureRing", NamingTextureRing)
    monkeypatch.setattr(color_grade.TextureToWrite, "of_texture", staticmethod(lambda texture, color: (texture, color)))
    gpu = RequestingGpu()
    picture, displayed = PictureInputPin(), RecordingOutputPin()
    display, view = ValueInput(DEFAULT_DISPLAY), ValueInput(DEFAULT_VIEW)
    each_frame = OutputTransform.__wrapped__(
        ctx=SimpleNamespace(project_directory=str(tmp_path)),
        picture=picture,
        display=display,
        view=view,
        displayed=displayed,
    )
    not_ready: "list[str]" = []
    ready: "list[bool]" = []
    timings: "list[tuple[str, float]]" = []

    def one_frame(
        space: "str | None" = None,
        range: "str | None" = None,
        surface_id: str = "light-1",
        size: "tuple[int, int]" = (64, 36),
        picture_format: str = "rgba16_float",
        timestamp_ns: int = 7,
    ) -> None:
        picture.next_frame = SimpleNamespace(
            surface_id=surface_id,
            width=size[0],
            height=size[1],
            format=picture_format,
            timestamp_ns=timestamp_ns,
            color=SimpleNamespace(space=space, range=range),
        )
        one_run()

    def one_run() -> None:
        """A run with no picture of its own waiting, but for the one `one_frame` sets."""
        each_frame(
            SimpleNamespace(
                gpu_limited_access=gpu,
                report_timing=lambda name, ms: timings.append((name, ms)),
                report_not_ready=not_ready.append,
                report_ready=lambda: ready.append(True),
            )
        )

    return SimpleNamespace(
        one_frame=one_frame,
        one_run=one_run,
        gpu=gpu,
        displayed=displayed,
        view=view,
        not_ready=not_ready,
        ready=ready,
        timings=timings,
    )


def test_it_hands_nothing_on_until_its_transform_is_built_then_draws_display_color(running_node):
    running_node.one_frame("ACEScg")
    assert running_node.displayed.writes == []
    assert running_node.not_ready == [
        f"Output transform hands nothing on: its transform to {DEFAULT_DISPLAY} through {DEFAULT_VIEW} is still being built"
    ]
    (request,) = running_node.gpu.requests
    assert request.arguments["color_attachment_formats"] == ["rgba8_unorm"]
    assert "ocio_transform" in request.arguments["fragment_source"], "the shader OCIO wrote"

    running_node.gpu.build_them_all()
    running_node.one_frame("ACEScg")

    ((output, color), timestamp) = running_node.displayed.writes[0]
    assert (output, timestamp) == ("output-64x36", 7)
    assert color.space == "sRGB - Display" and color.transfer == "srgb"
    (label, arguments), = [draw for draw in running_node.gpu.draws if draw[0] == "output-transform"]
    assert arguments["bindings"][ocio_gpu.PICTURE_BINDING] == "light-1"
    assert running_node.ready == [True]
    assert running_node.timings == [], "a draw's GPU time arrives with a later draw"
    running_node.one_frame("ACEScg")
    assert running_node.timings == [("output transform", 0.25)], "the GPU time is reported as its own"


def the_drawn_pictures(running_node: SimpleNamespace) -> "list[tuple[str, str, tuple[int, int]]]":
    """What each draw of the transform read, drew into and covered."""
    return [
        (arguments["bindings"][ocio_gpu.PICTURE_BINDING], arguments["color_targets"][0], arguments["extent"])
        for label, arguments in running_node.gpu.draws
        if label == "output-transform"
    ]


def test_its_program_is_declared_once_and_each_frame_names_its_picture_and_size(running_node):
    """Mental-revert: declare the program in every frame, or have its extent and output fixed at
    the first picture's size, and the count of declarations or the resized draw differs."""
    running_node.one_frame("ACEScg")
    running_node.gpu.build_them_all()
    running_node.one_frame("ACEScg", surface_id="light-1")
    running_node.one_frame("ACEScg", surface_id="light-2")
    running_node.one_frame("ACEScg", surface_id="light-3", size=(32, 18))

    assert the_drawn_pictures(running_node) == [
        ("light-1", "output-64x36", (64, 36)),
        ("light-2", "output-64x36", (64, 36)),
        ("light-3", "output-32x18", (32, 18)),
    ]
    assert [written[0] for written, _ in running_node.displayed.writes] == [
        "output-64x36",
        "output-64x36",
        "output-32x18",
    ]
    (program,) = running_node.gpu.programs.values()
    (declaration,) = program.declarations
    assert declaration.imports == [("picture", "texture", "rgba16_float", ["texture_binding"])]


def test_its_program_is_declared_again_for_another_transform_or_picture_format(running_node):
    """Mental-revert: remember only that the program was declared, and the second color space is
    drawn through the first one's kernel and tables, or the second format is refused each frame."""
    running_node.one_frame("ACEScg")
    running_node.one_frame("ACES2065-1")
    running_node.gpu.build_them_all()
    running_node.one_frame("ACEScg")
    running_node.one_frame("ACES2065-1")
    running_node.one_frame("ACES2065-1", picture_format="rgba32_float")

    (program,) = running_node.gpu.programs.values()
    assert [declaration.imports[0][2] for declaration in program.declarations] == [
        "rgba16_float",
        "rgba16_float",
        "rgba32_float",
    ]
    first, second, third = [declaration.draws[0][0] for declaration in program.declarations]
    assert first is not second, "each color space has a kernel of its own"
    assert second is third


def test_a_refused_frame_has_its_program_declared_again_and_a_dropped_one_does_not(running_node):
    """Mental-revert: keep the declaration on a refusal, and a program the engine invalidated is
    refused for good; forget it on every raise, and each dropped frame costs a declaration."""
    running_node.one_frame("ACEScg")
    running_node.gpu.build_them_all()
    running_node.one_frame("ACEScg")
    (program,) = running_node.gpu.programs.values()

    program.raises_next = FrameDropped("two frames are on the GPU")
    with pytest.raises(FrameDropped):
        running_node.one_frame("ACEScg")
    running_node.one_frame("ACEScg")
    assert len(program.declarations) == 1

    program.raises_next = FrameProgramRefused("output-transform", "a surface it reads was released")
    with pytest.raises(FrameProgramRefused):
        running_node.one_frame("ACEScg")
    running_node.one_frame("ACEScg")
    assert len(program.declarations) == 2
    assert len(running_node.displayed.writes) == 3, "neither raised frame hands anything on"


def test_a_picture_the_gpu_still_writes_goes_out_in_the_next_run_and_the_one_before_it_not_again(running_node):
    """Mental-revert: hand on the picture before again, and two go out as of 100, which an encoder
    sends as two frames of one time; do not name a skipped picture again, and the second is never
    drawn."""
    running_node.one_frame("ACEScg")
    running_node.gpu.build_them_all()
    running_node.one_frame("ACEScg", surface_id="light-1", timestamp_ns=100)
    (program,) = running_node.gpu.programs.values()

    program.still_written_by_the_gpu = {"light-2"}
    running_node.one_frame("ACEScg", surface_id="light-2", timestamp_ns=200)
    assert [timestamp for _, timestamp in running_node.displayed.writes] == [100]
    program.still_written_by_the_gpu = set()
    running_node.one_run()
    running_node.one_run()

    assert [picture for picture, _, _ in the_drawn_pictures(running_node)] == ["light-1", "light-1", "light-2"]
    assert [timestamp for _, timestamp in running_node.displayed.writes] == [100, 200]
    assert len(program.declarations) == 1


def test_a_picture_named_anew_goes_out_each_time_though_it_was_read_before(running_node):
    """Mental-revert: hand on nothing whenever the picture read is the one read last, and a node
    writing one picture over and over is shown once."""
    running_node.one_frame("ACEScg")
    running_node.gpu.build_them_all()
    running_node.one_frame("ACEScg", surface_id="light-1", timestamp_ns=100)
    running_node.one_frame("ACEScg", surface_id="light-1", timestamp_ns=200)

    assert [timestamp for _, timestamp in running_node.displayed.writes] == [100, 200]


def test_a_newer_picture_takes_the_place_of_one_the_gpu_had_yet_to_finish(running_node):
    """Mental-revert: name the skipped picture ahead of a newer one, and the third waits a run."""
    running_node.one_frame("ACEScg")
    running_node.gpu.build_them_all()
    running_node.one_frame("ACEScg", surface_id="light-1", timestamp_ns=100)
    (program,) = running_node.gpu.programs.values()
    program.still_written_by_the_gpu = {"light-2"}
    running_node.one_frame("ACEScg", surface_id="light-2", timestamp_ns=200)
    running_node.one_frame("ACEScg", surface_id="light-3", timestamp_ns=300)
    running_node.one_run()

    assert [timestamp for _, timestamp in running_node.displayed.writes] == [100, 300]


def test_a_picture_the_program_cannot_take_is_not_named_again_and_a_dropped_one_is(running_node):
    """Mental-revert: forget the picture on a refusal of the program only, and the run after a
    `ValueError` fails on the same picture; forget it on a drop too, and the third never goes
    out."""
    running_node.one_frame("ACEScg")
    running_node.gpu.build_them_all()
    running_node.one_frame("ACEScg", surface_id="light-1", timestamp_ns=100)
    (program,) = running_node.gpu.programs.values()
    program.raises_next = ValueError("light-2 is not a pooled frame")
    with pytest.raises(ValueError):
        running_node.one_frame("ACEScg", surface_id="light-2", timestamp_ns=200)
    running_node.one_run()
    assert [timestamp for _, timestamp in running_node.displayed.writes] == [100]

    program.raises_next = FrameDropped("two frames are on the GPU")
    with pytest.raises(FrameDropped):
        running_node.one_frame("ACEScg", surface_id="light-3", timestamp_ns=300)
    running_node.one_run()
    assert [timestamp for _, timestamp in running_node.displayed.writes] == [100, 300]


def test_it_imports_on_an_sdk_with_no_class_for_a_refused_program(monkeypatch: pytest.MonkeyPatch):
    """The SDK is in the project's venv and may be older than the nodes.

    Mental-revert: import `FrameProgramRefused` from `tatolab.sdk`, and the node cannot be imported
    there."""
    monkeypatch.delattr(tatolab.sdk, "FrameProgramRefused")
    for name in ("_pictures_named_for_one_import", "output_transform"):
        module = importlib.import_module(f"core_nodes.{name}")
        # Both put back as they were once the test is done.
        monkeypatch.setattr(core_nodes, name, module)
        monkeypatch.delitem(sys.modules, module.__name__)

    imported = importlib.import_module("core_nodes.output_transform")

    assert imported is not output_transform
    assert imported.OutputTransform is not None
    assert imported.FrameProgramRefused is RuntimeError


def test_the_draw_an_older_output_transform_calls_draws_every_picture_as_it_is_handed_it():
    """The Core Nodes a runtime ships may be older than the project's SDK, and name no picture
    again.

    Mental-revert: have the SDK's `draw_through_the_display_view` run a frame program, and a picture
    the GPU still writes, with none after it, never goes out."""
    gpu, displayed = RequestingGpu(), RecordingOutputPin()
    transforms = ocio_gpu.TransformsDrawnFromTheFrame("Output transform", "rgba8_unorm", "output-transform")
    frame_ctx = SimpleNamespace(
        gpu_limited_access=gpu,
        report_timing=lambda name, ms: None,
        report_not_ready=lambda why: None,
        report_ready=lambda: None,
    )
    config = OCIO.Config.CreateFromFile(STUDIO_CONFIG)
    ring = SimpleNamespace(next_texture_for_this_frame=lambda gpu, width, height: DrawnInto(width, height))
    for number in range(3):
        frame = SimpleNamespace(
            surface_id=f"light-{number}", width=64, height=36, timestamp_ns=number, color=SimpleNamespace(range=None)
        )
        transforms.draw_through_the_display_view(
            frame_ctx, frame, "ACEScg", (DEFAULT_DISPLAY, DEFAULT_VIEW), ("studio", config), ring, displayed
        )
        gpu.build_them_all()

    assert [timestamp for _, timestamp in displayed.writes] == [1, 2]
    assert gpu.programs == {}


def test_draw_takes_the_texture_to_draw_into_and_the_name_its_gpu_time_is_reported_under():
    """The Core Nodes a runtime ships call `draw` on whichever SDK a project's venv holds.

    Mental-revert: have `draw` take an output ring or answer its texture, and a Core Node written
    for the one signature raises on an SDK holding the other."""
    gpu = RequestingGpu()
    transforms = ocio_gpu.TransformsDrawnFromTheFrame("A node", "rgba16_float", "a-node")
    timings: "list[tuple[str, float]]" = []
    frame_ctx = SimpleNamespace(
        gpu_limited_access=gpu,
        report_timing=lambda name, ms: timings.append((name, ms)),
        report_not_ready=lambda why: None,
        report_ready=lambda: None,
    )
    transform = ocio_gpu.RequestedOcioTransform(
        gpu,
        OCIO.Config.CreateFromFile(STUDIO_CONFIG),
        OCIO.ColorSpaceTransform(src="ACEScg", dst="ACES2065-1"),
        "rgba16_float",
        label="a-node",
    )
    gpu.build_them_all()
    assert transform.ready(gpu)
    frame = SimpleNamespace(surface_id="light-1", width=64, height=36)
    for _ in range(2):
        assert transforms.draw(frame_ctx, transform, frame, "the target", "a timing") is None

    drawn = [arguments for label, arguments in gpu.draws if label == "a-node"]
    assert [arguments["color_targets"] for arguments in drawn] == [["the target"]] * 2
    assert timings == [("a timing", 0.25)]
    assert gpu.programs == {}


def test_each_color_space_a_picture_names_gets_its_own_transform_and_one_naming_none_reads_as_linear_rec709(
    running_node, monkeypatch: pytest.MonkeyPatch
):
    asked: "list[tuple[str, str, str]]" = []
    real = ocio_gpu.display_view_transform
    monkeypatch.setattr(
        ocio_gpu,
        "display_view_transform",
        lambda config, space, display, view: asked.append((space, display, view)) or real(config, space, display, view),
    )
    running_node.one_frame("ACEScg")
    running_node.one_frame(None)
    running_node.one_frame("ACEScg")

    assert [space for space, _, _ in asked] == ["ACEScg", "Linear Rec.709 (sRGB)"], "kept, so asked for once each"
    assert len(running_node.gpu.requests) == 2


def test_a_log_picture_decoded_from_video_levels_gets_a_transform_of_its_own_taking_it_back_to_its_codes(running_node):
    running_node.one_frame("S-Log3 S-Gamut3.Cine", "full")
    running_node.one_frame("S-Log3 S-Gamut3.Cine", "limited")

    full, limited = running_node.gpu.requests
    assert full.arguments["fragment_source"] != limited.arguments["fragment_source"], (
        "the limited-range picture's transform first takes it back to its recorded code values"
    )


def test_a_view_the_display_does_not_have_names_the_views_it_has(running_node):
    running_node.view.value = "Filmic"
    running_node.one_frame("ACEScg")

    assert running_node.displayed.writes == []
    (why,) = running_node.not_ready
    assert "the display 'sRGB - Display' has no view 'Filmic'; it has ACES 2.0 - SDR 100 nits (Rec.709)" in why


def test_the_transform_is_occios_from_the_named_space_through_the_view():
    config = OCIO.Config.CreateFromFile(STUDIO_CONFIG)
    transform = display_view_transform(config, "ACEScg", DEFAULT_DISPLAY, DEFAULT_VIEW)

    assert (transform.getSrc(), transform.getDisplay(), transform.getView()) == ("ACEScg", DEFAULT_DISPLAY, DEFAULT_VIEW)
    with pytest.raises(ValueError, match="a color space the config does not hold"):
        display_view_transform(config, "Not A Space", DEFAULT_DISPLAY, DEFAULT_VIEW)


def test_a_requested_transform_with_a_3d_table_is_ready_once_the_kernel_drawing_the_table_in_is_built(tmp_path: Path):
    gpu = RequestingGpu()
    transform = ocio_gpu.RequestedOcioTransform(
        gpu, OCIO.Config.CreateRaw(), color_grade.look_transform(str(a_cube_file(tmp_path))), "rgba16_float"
    )
    main, volume_copy = gpu.requests
    assert volume_copy.arguments["label"].endswith("-volume-copy")
    main.state = "ready"
    assert not transform.ready(gpu), "its table is not drawn in yet"

    volume_copy.state = "ready"
    assert transform.ready(gpu)
    assert any(label.endswith("-volume-copy") for label, _ in gpu.draws), "the table drawn in, slice by slice"
    drawn = transform.draw_arguments("light-1", "out", (8, 8))
    assert len(drawn["bindings"]) == 2, "the picture and its table"


def test_a_fifth_color_space_lets_go_of_the_transform_asked_for_longest_ago_and_its_tables(running_node):
    spaces = ["ACEScg", "Linear Rec.709 (sRGB)", "ACES2065-1", "Linear P3-D65", "Linear Rec.2020"]
    for space in spaces[:4]:
        running_node.one_frame(space)
    first_tables = list(running_node.gpu.acquired[:2])
    assert first_tables and not any(table.closed for table in first_tables)

    running_node.one_frame(spaces[4])

    assert all(table.closed for table in first_tables), "the ACEScg transform's two tables let go"
    assert not any(table.closed for table in running_node.gpu.acquired[2:])


def test_a_transform_the_gpu_refuses_says_why_and_hands_nothing_on(running_node):
    running_node.one_frame("ACEScg")
    (request,) = running_node.gpu.requests
    request.state, request.refusal = "refused", "slangc: no entry point"

    running_node.one_frame("ACEScg")

    assert running_node.displayed.writes == []
    assert running_node.not_ready[-1] == "Output transform hands nothing on: the GPU refused its transform: slangc: no entry point"


def test_the_output_transforms_shader_transforms_each_pixel_as_the_color_it_is_of_and_keeps_its_coverage():
    config = OCIO.Config.CreateFromFile(STUDIO_CONFIG)
    description = ocio_gpu.shader_description(
        config, display_view_transform(config, "ACEScg", DEFAULT_DISPLAY, DEFAULT_VIEW)
    )
    premultiplied = ocio_gpu.shader_of(description.getShaderText(), premultiplied=True).fragment_source
    straight = ocio_gpu.shader_of(description.getShaderText()).fragment_source

    assert "picture = float4(picture.rgb / coverage, 1.0);" in premultiplied
    assert "return float4(transformed.rgb * coverage, coverage);" in premultiplied
    assert "coverage" not in straight, "a grade's straight picture is transformed as it is"


def test_a_volume_that_fails_to_upload_is_tried_again_alone(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    gpu = RequestingGpu()
    transform = ocio_gpu.RequestedOcioTransform(
        gpu, OCIO.Config.CreateRaw(), color_grade.look_transform(str(a_cube_file(tmp_path))), "rgba16_float"
    )
    gpu.build_them_all()
    real = ocio_gpu._upload_volume
    monkeypatch.setattr(ocio_gpu, "_upload_volume", lambda *arguments: (_ for _ in ()).throw(RuntimeError("refused")))
    with pytest.raises(RuntimeError):
        transform.ready(gpu)
    monkeypatch.setattr(ocio_gpu, "_upload_volume", real)
    assert transform.ready(gpu)


def test_the_output_transform_reads_the_picture_as_premultiplied(running_node):
    running_node.one_frame("ACEScg")

    (request,) = running_node.gpu.requests
    assert "return float4(transformed.rgb * coverage, coverage);" in request.arguments["fragment_source"]


def test_a_config_the_project_names_that_does_not_open_says_why_and_hands_nothing_on(running_node, tmp_path: Path):
    import json

    (tmp_path / "tatolab-project.json").write_text(json.dumps({"ocio": "color/missing.ocio"}))
    running_node.one_frame("ACEScg")

    assert running_node.gpu.requests == []
    assert running_node.not_ready[-1].startswith("Output transform hands nothing on: there is no OCIO config at")


def test_its_display_and_view_say_they_take_a_display_and_a_view_of_the_config():
    controls = {
        port["name"]: port["pin_declaration"].get("annotations", {}).get("control")
        for port in getattr(OutputTransform, NODE_DECLARATION_INPUT_PORTS_STAMP)
    }
    assert (controls["display"], controls["view"]) == ("ocio_display", "ocio_view")
