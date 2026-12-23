# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A port viewer's display view drawn by its frame program: the pictures a viewer is linked to are
in whichever format their node writes, so the program follows the picture's."""

from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace

import pytest

from tatolab.sdk import _display_view_of_a_viewer as display_view_module
from tatolab.sdk import ocio_gpu
from tatolab.sdk.color_config import DEFAULT_DISPLAY, DEFAULT_VIEW

from test_color_grade import NamingTextureRing, PictureInputPin, RecordingOutputPin, ValueInput
from test_output_transform import RecordingFrame, RequestingGpu


@pytest.fixture
def running_view(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> SimpleNamespace:
    monkeypatch.setattr(display_view_module, "NodeOutputTextureRing", NamingTextureRing)
    monkeypatch.setattr(ocio_gpu.TextureToWrite, "of_texture", staticmethod(lambda texture, color: (texture, color)))
    gpu = RequestingGpu()
    picture, displayed = PictureInputPin(), RecordingOutputPin()
    each_frame = display_view_module.DisplayViewOfAViewer.__wrapped__(
        ctx=SimpleNamespace(project_directory=str(tmp_path)),
        picture=picture,
        display=ValueInput(DEFAULT_DISPLAY),
        view=ValueInput(DEFAULT_VIEW),
        displayed=displayed,
    )

    def one_run() -> None:
        each_frame(
            SimpleNamespace(
                gpu_limited_access=gpu,
                report_timing=lambda name, ms: None,
                report_not_ready=lambda why: None,
                report_ready=lambda: None,
            )
        )

    def one_frame(surface_id: str, picture_format: str, timestamp_ns: int) -> None:
        picture.next_frame = SimpleNamespace(
            surface_id=surface_id,
            width=64,
            height=36,
            format=picture_format,
            timestamp_ns=timestamp_ns,
            color=SimpleNamespace(space="ACEScg", range=None),
        )
        one_run()

    one_frame("unbuilt-1", "rgba16_float", 1)
    gpu.build_them_all()
    return SimpleNamespace(one_frame=one_frame, one_run=one_run, gpu=gpu, displayed=displayed)


def test_a_viewer_follows_its_picture_to_another_format(running_view: SimpleNamespace):
    """Mental-revert: keep the program declared for the first picture's format, and the count of
    declarations is one, whose import the engine refuses the second format for."""
    running_view.one_frame("half-1", "rgba16_float", 10)
    running_view.one_frame("half-2", "rgba16_float", 20)
    running_view.one_frame("full-1", "rgba32_float", 30)

    (program,) = running_view.gpu.programs.values()
    assert [declaration.imports for declaration in program.declarations] == [
        [("picture", "texture", "rgba16_float", ["texture_binding"])],
        [("picture", "texture", "rgba32_float", ["texture_binding"])],
    ]
    drawn = [arguments for label, arguments in running_view.gpu.draws if label == "viewer-display-view"]
    assert [arguments["bindings"][ocio_gpu.PICTURE_BINDING] for arguments in drawn] == ["half-1", "half-2", "full-1"]
    assert [(written[0], written[1].space, timestamp) for written, timestamp in running_view.displayed.writes] == [
        ("output-64x36", "sRGB - Display", 10),
        ("output-64x36", "sRGB - Display", 20),
        ("output-64x36", "sRGB - Display", 30),
    ]


def test_a_viewer_shows_a_picture_the_gpu_had_yet_to_finish_in_its_next_run(running_view: SimpleNamespace):
    """Mental-revert: have the viewer return where nothing newer arrived, and the second picture
    is never shown; hand on the picture before it again, and two go out as of 10."""
    running_view.one_frame("half-1", "rgba16_float", 10)
    (program,) = running_view.gpu.programs.values()
    program.still_written_by_the_gpu = {"half-2"}
    running_view.one_frame("half-2", "rgba16_float", 20)
    program.still_written_by_the_gpu = set()
    running_view.one_run()

    assert [timestamp for _, timestamp in running_view.displayed.writes] == [10, 20]


def test_a_viewer_names_no_picture_again_the_program_cannot_take(running_view: SimpleNamespace):
    """Mental-revert: forget the picture on a refusal of the program only, and the run after it
    fails on the same picture."""
    running_view.one_frame("half-1", "rgba16_float", 10)
    (program,) = running_view.gpu.programs.values()
    program.raises_next = ValueError("half-2 is not a pooled frame")
    with pytest.raises(ValueError):
        running_view.one_frame("half-2", "rgba16_float", 20)
    running_view.one_run()

    assert [timestamp for _, timestamp in running_view.displayed.writes] == [10]


def test_a_viewer_on_a_runtime_whose_frame_does_not_say_what_it_read_shows_the_picture_named(
    running_view: SimpleNamespace, monkeypatch: pytest.MonkeyPatch
):
    """The SDK is the project's own and may be newer than the runtime.

    Mental-revert: ask every frame what it read, and the viewer fails on each picture."""
    monkeypatch.delattr(RecordingFrame, "surface_id_read_by")
    running_view.one_frame("half-1", "rgba16_float", 10)
    running_view.one_frame("half-2", "rgba16_float", 20)
    running_view.one_run()

    assert [timestamp for _, timestamp in running_view.displayed.writes] == [10, 20]
