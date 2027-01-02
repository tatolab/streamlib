# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Motion Blur declares its passes once for what arrives with a picture, draws each picture with its
own motion, and hands a picture on in the format, color and time it came in."""

from __future__ import annotations

import shutil
import struct
import subprocess
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

from tatolab.sdk import FrameProgramRefused

from core_nodes import motion_blur
from core_nodes.motion_blur import MotionBlur
from test_color_grade import NamingTextureRing, PictureInputPin, RecordingGpu, RecordingOutputPin, ValueInput

COLOR = SimpleNamespace(space="ACEScg", range=None)


class RecordingDeclaration:
    def __init__(self, program: "RecordingMotionBlurProgram") -> None:
        self._program = program
        self.imports: "dict[str, str]" = {}
        self.draws: "list[tuple[str, dict[str, Any]]]" = []
        self.shift_by_transient: "dict[str, int]" = {}

    def __enter__(self) -> "RecordingDeclaration":
        return self

    def __exit__(self, exception_type: Any, *_: Any) -> bool:
        if exception_type is None:
            self._program.declarations.append(self)
        return False

    def imported(self, name: str, kind: str, texture_format: str, usage: "list[str]") -> str:
        assert (kind, usage) == ("texture", ["texture_binding"])
        self.imports[name] = texture_format
        return name

    def per_frame_bytes(self, name: str, initial: bytes) -> "tuple[str, int]":
        return name, len(initial)

    def transient_of_the_extent(self, name: str, texture_format: str, usage: "list[str]", shift: int) -> str:
        assert "render_attachment" in usage
        self.shift_by_transient[name] = shift
        return name

    def export_of_the_extent(self, ring: NamingTextureRing) -> str:
        self.export_format = ring.texture_format
        return "the export"

    def of_the_extent(self, shift: int = 0) -> int:
        return shift

    def draw(self, kernel: Any, **arguments: Any) -> None:
        self.draws.append((kernel.label, arguments))


class RecordingFrame:
    def __init__(self, program: "RecordingMotionBlurProgram") -> None:
        self._program = program
        self.named: "dict[str, str]" = {}
        #: What the GPU waits for, rather than read the one before it.
        self.waits_for: "set[str]" = set()
        self.settings: "dict[str, bytes]" = {}

    def __enter__(self) -> "RecordingFrame":
        return self

    def __exit__(self, exception_type: Any, *_: Any) -> bool:
        raised, self._program.raises_next = self._program.raises_next, None
        if exception_type is None and raised is not None:
            raise raised
        if exception_type is None:
            self._program.frames.append(self)
        return False

    def set_extent(self, width: int, height: int) -> None:
        self.extent = (width, height)

    def import_frame(self, imported: str, surface_id: str) -> None:
        self.named[imported] = surface_id

    def import_frame_waiting_for_it(self, imported: str, surface_id: str) -> None:
        self.import_frame(imported, surface_id)
        self.waits_for.add(imported)

    def set(self, declared: "tuple[str, int]", value: bytes) -> None:
        name, size = declared
        assert len(value) == size
        self.settings[name] = value

    def surface_id_read_by(self, imported: str) -> str:
        return self._program.reads_instead.get(imported, self.named[imported])


class RecordingMotionBlurProgram:
    def __init__(self) -> None:
        self.declarations: "list[RecordingDeclaration]" = []
        self.frames: "list[RecordingFrame]" = []
        self.raises_next: "Exception | None" = None
        #: The surface an import reads in place of the one named, as while the GPU still writes that.
        self.reads_instead: "dict[str, str]" = {}

    def declare(self, extent: "tuple[int, int]") -> RecordingDeclaration:
        del extent
        return RecordingDeclaration(self)

    def frame(self) -> RecordingFrame:
        return RecordingFrame(self)

    def exported(self, ring: NamingTextureRing) -> str:
        return f"blurred in {ring.texture_format}"


FORMATS = {"motion": "rg16_float", "depth": "r32_float", "mask": "r8_unorm"}


@pytest.fixture
def running_node(monkeypatch: pytest.MonkeyPatch) -> SimpleNamespace:
    monkeypatch.setattr(motion_blur, "NodeOutputTextureRing", NamingTextureRing)
    monkeypatch.setattr(motion_blur.TextureToWrite, "of_texture", staticmethod(lambda texture, color: (texture, color)))
    program = RecordingMotionBlurProgram()
    gpu = RecordingGpu()
    gpu.frame_program = lambda name: {"motion blur": program}[name]
    pins = {name: PictureInputPin() for name in ("picture", *FORMATS)}
    blurred, shutter_angle = RecordingOutputPin(), ValueInput(180.0)
    each_frame = MotionBlur.__wrapped__(
        ctx=SimpleNamespace(gpu_full_access=gpu), **pins, shutter_angle=shutter_angle, blurred=blurred
    )

    def run(
        picture: "int | None" = None,
        *,
        picture_format: str = "rgba16_float",
        size: "tuple[int, int]" = (64, 36),
        motion_size: "tuple[int, int] | None" = None,
        **companions: int,
    ) -> None:
        """One run in which a picture made at `picture`, and each of `companions` by its time, arrive."""

        def texture(name: str, time: int, texture_format: str, extent: "tuple[int, int]") -> SimpleNamespace:
            return SimpleNamespace(
                surface_id=f"{name} {time}", width=extent[0], height=extent[1], format=texture_format,
                timestamp_ns=time, color=COLOR,
            )

        if picture is not None:
            pins["picture"].next_frame = texture("picture", picture, picture_format, size)
        for name, time in companions.items():
            pins[name].next_frame = texture(name, time, FORMATS[name], motion_size or size)
        each_frame(SimpleNamespace(gpu_limited_access=gpu))

    return SimpleNamespace(run=run, program=program, blurred=blurred, shutter_angle=shutter_angle)


def the_moving_settings(frame: RecordingFrame) -> "tuple[Any, ...]":
    return motion_blur._MOVING_SETTINGS.unpack(frame.settings["moving settings"])


def times_written(running_node: SimpleNamespace) -> "list[int]":
    return [time for _, time in running_node.blurred.writes]


def test_the_motion_is_taken_down_to_tiles_the_picture_is_gathered_by(running_node):
    running_node.run(1, motion=1, depth=1, mask=1)

    (declared,) = running_node.program.declarations
    assert declared.imports == {"picture": "rgba16_float", **FORMATS}
    assert [label for label, _ in declared.draws] == [
        "motion-blur-moving",
        "motion-blur-blocks",
        "motion-blur-tiles-5",
        "motion-blur-around",
        "motion-blur-gather-rgba16_float",
    ]
    assert [arguments["extent"] for _, arguments in declared.draws] == [0, 2, 5, 5, 0]
    for _, arguments in declared.draws[:-1]:
        (target,) = arguments["color_targets"]
        assert declared.shift_by_transient[target] == arguments["extent"]
    assert declared.draws[-1][1]["bindings"] == {"picture": "picture", "moving": "moving", "fastest_around": "around"}
    (frame,) = running_node.program.frames
    assert frame.named == {name: f"{name} 1" for name in ("picture", *FORMATS)}
    assert running_node.blurred.writes == [(("blurred in rgba16_float", COLOR), 1)]
    assert {arguments["name"] for _, arguments in declared.draws} == {"motion blur"}


def test_half_the_smear_each_way_follows_the_shutter_and_the_motion_s_own_size(running_node):
    running_node.run(1, motion=1)
    running_node.shutter_angle.value = 90.0
    running_node.run(2, motion=2, motion_size=(32, 9))

    first, second = running_node.program.frames
    assert the_moving_settings(first) == (0.25, 0.25, 32.0, 0, 0)
    assert the_moving_settings(second) == (0.25, 0.5, 32.0, 0, 0)
    assert len(running_node.program.declarations) == 1


def test_a_motion_found_over_several_pictures_smears_as_much_as_one_picture_s(running_node):
    running_node.run(1, motion=1)
    running_node.run(2)
    running_node.run(3)
    running_node.run(motion=3)

    assert times_written(running_node) == [1, 3]
    assert the_moving_settings(running_node.program.frames[-1])[:2] == (0.125, 0.125)


def test_a_tall_picture_takes_larger_tiles_and_smears_farther(running_node):
    running_node.run(1, motion=1, size=(3840, 2160))

    (declared,) = running_node.program.declarations
    assert declared.draws[2][0] == "motion-blur-tiles-6" and declared.shift_by_transient["tiles"] == 6
    (frame,) = running_node.program.frames
    assert the_moving_settings(frame)[2] == 64.0
    assert struct.unpack("<3I", frame.settings["gather settings"]) == (0, 1, 6)


def test_with_no_motion_or_a_shut_shutter_the_picture_is_drawn_as_it_came_and_waits_for_nothing(running_node):
    running_node.run(1)
    running_node.run(2, motion=2)
    running_node.shutter_angle.value = 0.0
    running_node.run(3)

    assert times_written(running_node) == [1, 2, 3]
    without, with_motion, shut = running_node.program.declarations
    for declared in (without, shut):
        assert declared.imports == {"picture": "rgba16_float"}
        ((label, arguments),) = declared.draws
        assert label == "motion-blur-gather-rgba16_float"
        assert arguments["bindings"] == {"picture": "picture", "moving": "picture", "fastest_around": "picture"}
    assert "motion" in with_motion.imports
    for frame in (running_node.program.frames[0], running_node.program.frames[2]):
        assert struct.unpack("<3I", frame.settings["gather settings"])[1] == 0


def test_with_no_motion_a_picture_waits_for_no_depth_or_mask(running_node):
    running_node.run(1, depth=1, mask=1)
    running_node.run(2)
    running_node.run(3)
    assert times_written(running_node) == [1, 2, 3]


def test_the_gpu_waits_for_the_picture_and_what_is_of_it_rather_than_read_another_s(running_node):
    running_node.run(1, motion=1, depth=1, mask=1)
    (frame,) = running_node.program.frames
    assert frame.waits_for == set(frame.named) == {"picture", "motion", "depth", "mask"}


def test_a_picture_drawn_from_another_frame_s_motion_is_not_handed_on_but_drawn_again(running_node):
    running_node.run(1, motion=1)
    running_node.program.reads_instead = {"motion": "motion 1"}
    running_node.run(2, motion=2)
    assert times_written(running_node) == [1]
    running_node.program.reads_instead = {}
    running_node.run()

    assert times_written(running_node) == [1, 2]


def test_an_8_bit_picture_leaves_as_one_and_is_read_as_srgb(running_node):
    running_node.run(1, picture_format="rgba8_unorm", motion=1)

    (declared,) = running_node.program.declarations
    assert declared.export_format == "rgba8_unorm"
    assert struct.unpack("<3I", running_node.program.frames[0].settings["gather settings"]) == (1, 1, 5)


def test_a_refused_frame_is_not_named_again_and_the_program_is_declared_again(running_node):
    running_node.run(1, motion=1)
    running_node.program.raises_next = FrameProgramRefused("motion blur", "the motion is gone")
    with pytest.raises(FrameProgramRefused):
        running_node.run(2, motion=2)
    running_node.run()
    running_node.run(3, motion=3)

    assert times_written(running_node) == [1, 3]
    assert len(running_node.program.declarations) == 2


def test_a_picture_in_another_format_says_which_formats_it_takes(running_node):
    with pytest.raises(ValueError, match="rgba16_float or rgba8_unorm.*bgra8_unorm"):
        running_node.run(1, picture_format="bgra8_unorm")
    running_node.run()
    assert running_node.program.declarations == []


@pytest.mark.parametrize(
    "source",
    [
        pytest.param(motion_blur.MOVING_SLANG, id="moving"),
        pytest.param(motion_blur.fastest_of_a_block_slang(2, 0), id="blocks"),
        pytest.param(motion_blur.fastest_of_a_block_slang(3, 1), id="tiles"),
        pytest.param(motion_blur.FASTEST_AROUND_SLANG, id="around"),
        pytest.param(motion_blur.GATHER_SLANG, id="gather"),
    ],
)
def test_each_shader_compiles(source: str, tmp_path: Path):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (tmp_path / "blur.slang").write_text(source)
    compiled = subprocess.run(
        [slangc, "blur.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "blur.spv"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert compiled.returncode == 0, compiled.stderr
