# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Bloom declares its passes once for the formats that arrive, and each frame names its picture,
its mask and its settings; a picture leaves in the format and color it came in."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

from tatolab.sdk import Color, FrameProgramRefused

from core_nodes import bloom
from core_nodes.bloom import BLOOM_LEVELS, GLOWS, STREAKS, Bloom
from test_color_grade import NamingTextureRing, PictureInputPin, RecordingGpu, RecordingOutputPin, ValueInput

COLOR = SimpleNamespace(space="ACEScg", range=None)
STREAK_COLOR = Color(0.25, 0.5, 1.0, 1.0)


def the_glow_added(strength: float, picture_is_srgb: int, halation: float = 0.0, streaks: float = 0.0) -> bytes:
    return bloom._ADD_GLOW_SETTINGS.pack(
        strength / BLOOM_LEVELS, picture_is_srgb, halation / (BLOOM_LEVELS - 1), streaks, 0.25, 0.5, 1.0, 1.0
    )


class RecordingDeclaration:
    def __init__(self, program: "RecordingBloomProgram") -> None:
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
        assert texture_format == "rgba16_float" and "render_attachment" in usage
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
    def __init__(self, program: "RecordingBloomProgram") -> None:
        self._program = program
        self.named: "dict[str, str]" = {}
        self.settings: "dict[str, bytes]" = {}
        self.enabled: "dict[str, bool]" = {}
        self.gpu_times_of_completed_ticks = [SimpleNamespace(gpu_time_of_each_pass=[("bloom", 0.25), ("bloom", 0.5)])]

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

    def enable(self, flag: str, is_on: bool) -> None:
        self.enabled[flag] = is_on

    def set(self, declared: "tuple[str, int]", value: bytes) -> None:
        name, size = declared
        assert len(value) == size
        self.settings[name] = value

    def surface_id_read_by(self, imported: str) -> str:
        return self.named[imported]


class RecordingBloomProgram:
    def __init__(self) -> None:
        self.declarations: "list[RecordingDeclaration]" = []
        self.frames: "list[RecordingFrame]" = []
        self.raises_next: "Exception | None" = None

    def declare(self, extent: "tuple[int, int]") -> RecordingDeclaration:
        del extent
        return RecordingDeclaration(self)

    def frame(self) -> RecordingFrame:
        return RecordingFrame(self)

    def exported(self, ring: NamingTextureRing) -> str:
        return f"bloomed in {ring.texture_format}"


@pytest.fixture
def running_node(monkeypatch: pytest.MonkeyPatch) -> SimpleNamespace:
    monkeypatch.setattr(bloom, "NodeOutputTextureRing", NamingTextureRing)
    monkeypatch.setattr(bloom.TextureToWrite, "of_texture", staticmethod(lambda texture, color: (texture, color)))
    program = RecordingBloomProgram()
    gpu = RecordingGpu()
    gpu.frame_program = lambda name: {"bloom": program}[name]
    picture, mask, bloomed = PictureInputPin(), PictureInputPin(), RecordingOutputPin()
    strength, threshold = ValueInput(0.4), ValueInput(3.0)
    streaks, halation = ValueInput(0.0), ValueInput(0.0)
    timings: "list[tuple[str, float]]" = []
    each_frame = Bloom.__wrapped__(
        ctx=SimpleNamespace(gpu_full_access=gpu),
        picture=picture,
        mask=mask,
        strength=strength,
        threshold=threshold,
        streaks=streaks,
        streak_color=ValueInput(STREAK_COLOR),
        halation=halation,
        bloomed=bloomed,
    )

    def one_frame(picture_format: str = "rgba16_float", mask_format: "str | None" = None, size: "tuple[int, int]" = (64, 36)):
        picture.next_frame = SimpleNamespace(
            surface_id="light", width=size[0], height=size[1], format=picture_format, timestamp_ns=7, color=COLOR
        )
        if mask_format is not None:
            mask.next_frame = SimpleNamespace(surface_id="covered", format=mask_format)
        each_frame(
            SimpleNamespace(gpu_limited_access=gpu, report_timing=lambda name, ms: timings.append((name, ms)))
        )

    return SimpleNamespace(
        one_frame=one_frame,
        program=program,
        bloomed=bloomed,
        strength=strength,
        threshold=threshold,
        streaks=streaks,
        halation=halation,
        timings=timings,
    )


def test_the_chain_halves_the_picture_level_by_level_and_adds_each_back_on_the_way_up(running_node):
    running_node.one_frame()

    (declared,) = running_node.program.declarations
    chain = [drawn for drawn in declared.draws[:-1] if drawn[1]["enabled_by"] == GLOWS]
    last, add_glow = declared.draws[-1]
    assert [arguments["extent"] for _, arguments in chain] == [1, 2, 3, 4, 3, 2, 1]
    for _, arguments in chain:
        (target,) = arguments["color_targets"]
        assert declared.shift_by_transient[target] == arguments["extent"]
    assert last == "bloom-add-glow-rgba16_float"
    assert add_glow["bindings"] == {
        "picture": "picture", "glow": "up 0", "near_glow": "up 1", "streaked": "streaks 2",
    }
    assert "enabled_by" not in add_glow, "with no strength the picture is still handed on"


def test_a_frame_names_its_picture_size_and_settings_and_declares_nothing_again(running_node):
    running_node.one_frame()
    running_node.strength.value, running_node.threshold.value = 0.8, 1.5
    running_node.one_frame(size=(32, 18))

    first, second = running_node.program.frames
    assert len(running_node.program.declarations) == 1
    assert (first.extent, second.extent) == ((64, 36), (32, 18))
    assert first.settings["bright light settings"] == bloom._BRIGHT_LIGHT_SETTINGS.pack(3.0, 0, 0)
    assert second.settings["bright light settings"] == bloom._BRIGHT_LIGHT_SETTINGS.pack(1.5, 0, 0)
    assert second.settings["add glow settings"] == the_glow_added(0.8, 0)
    assert running_node.bloomed.writes == [(("bloomed in rgba16_float", COLOR), 7)] * 2
    assert running_node.timings == [("bloom", 0.75)] * 2


def test_no_strength_draws_no_glow(running_node):
    running_node.strength.value = 0.0
    running_node.one_frame()

    (frame,) = running_node.program.frames
    assert frame.enabled == {GLOWS: False, STREAKS: False}
    assert len(running_node.bloomed.writes) == 1


def test_streaks_are_drawn_out_of_the_chain_s_second_level_only_while_they_are_asked_for(running_node):
    running_node.one_frame()
    running_node.strength.value, running_node.streaks.value = 0.0, 0.5
    running_node.one_frame()

    (declared,) = running_node.program.declarations
    drawn_out = [arguments for _, arguments in declared.draws[:-1] if arguments["enabled_by"] == STREAKS]
    assert [arguments["bindings"]["drawn_out"] for arguments in drawn_out] == ["down 1", "streaks 0", "streaks 1"]
    assert {declared.shift_by_transient[arguments["color_targets"][0]] for arguments in drawn_out} == {2}
    without, with_streaks = running_node.program.frames
    assert without.enabled == {GLOWS: True, STREAKS: False}
    assert with_streaks.enabled == {GLOWS: True, STREAKS: True}, "streaks need the chain, glow or none"
    assert with_streaks.settings["add glow settings"] == the_glow_added(0.0, 0, streaks=0.5)


def test_halation_needs_the_chain_and_no_streaks(running_node):
    running_node.strength.value, running_node.halation.value = 0.0, 0.6
    running_node.one_frame()

    (frame,) = running_node.program.frames
    assert frame.enabled == {GLOWS: True, STREAKS: False}
    assert frame.settings["add glow settings"] == the_glow_added(0.0, 0, halation=0.6)


def test_an_8_bit_picture_leaves_as_one_and_is_read_as_srgb(running_node):
    running_node.one_frame()
    running_node.one_frame("rgba8_unorm")

    declared = running_node.program.declarations
    assert [declaration.export_format for declaration in declared] == ["rgba16_float", "rgba8_unorm"]
    assert declared[1].draws[-1][0] == "bloom-add-glow-rgba8_unorm"
    frame = running_node.program.frames[-1]
    assert frame.settings["bright light settings"] == bloom._BRIGHT_LIGHT_SETTINGS.pack(3.0, 1, 0)
    assert frame.settings["add glow settings"] == the_glow_added(0.4, 1)


def test_the_newest_mask_is_held_for_the_pictures_after_it(running_node):
    running_node.one_frame()
    running_node.one_frame(mask_format="r8_unorm")
    running_node.one_frame()

    without, with_mask = running_node.program.declarations
    assert without.imports == {"picture": "rgba16_float"}
    assert without.draws[0][1]["bindings"] == {"above": "picture", "mask": "picture"}
    assert with_mask.imports == {"picture": "rgba16_float", "mask": "r8_unorm"}
    for frame in running_node.program.frames[1:]:
        assert frame.named == {"picture": "light", "mask": "covered"}
        assert frame.settings["bright light settings"] == bloom._BRIGHT_LIGHT_SETTINGS.pack(3.0, 0, 1)


def test_a_refused_frame_has_the_program_declared_again_without_the_mask_it_named(running_node):
    running_node.one_frame(mask_format="r8_unorm")
    running_node.program.raises_next = FrameProgramRefused("bloom", "the mask is gone")
    with pytest.raises(FrameProgramRefused):
        running_node.one_frame()
    running_node.one_frame()

    assert [set(declared.imports) for declared in running_node.program.declarations] == [{"picture", "mask"}, {"picture"}]
    assert running_node.program.frames[-1].named == {"picture": "light"}


def test_a_picture_in_another_format_says_which_formats_it_takes(running_node):
    with pytest.raises(ValueError, match="rgba16_float or rgba8_unorm.*bgra8_unorm"):
        running_node.one_frame("bgra8_unorm")
    assert running_node.program.declarations == []


@pytest.mark.parametrize(
    "source",
    [
        *(pytest.param(bloom.bloom_down_slang(level), id=f"down-{level}") for level in range(BLOOM_LEVELS)),
        *(pytest.param(bloom.bloom_up_slang(level), id=f"up-{level}") for level in range(BLOOM_LEVELS - 1)),
        *(pytest.param(bloom.streak_slang(index), id=f"streaks-{index}") for index in range(3)),
        pytest.param(bloom.ADD_GLOW_SLANG, id="add-glow"),
    ],
)
def test_each_shader_compiles(source: str, tmp_path: Path):
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (tmp_path / "bloom.slang").write_text(source)
    compiled = subprocess.run(
        [slangc, "bloom.slang", "-entry", "main", "-stage", "fragment", "-target", "spirv", "-o", "bloom.spv"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert compiled.returncode == 0, compiled.stderr
