# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The display view the runtime runs for a port viewer: a picture in a scene colour space is drawn
through the view as Output transform draws it, and one naming no colour space or already in a
display colour space is handed on as it came."""

from __future__ import annotations

import json
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import pytest

from tatolab.stream import _display_view_of_a_viewer as display_view_module
from tatolab.stream import ocio_gpu
from tatolab.stream.colour_config import DEFAULT_DISPLAY, DEFAULT_VIEW, STUDIO_CONFIG, open_colour_config


class ValueInput:
    def __init__(self, value: str) -> None:
        self.value = value

    def get(self) -> str:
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

    def write(self, frame: Any, timestamp_ns: "int | None" = None) -> None:
        self.writes.append((frame, timestamp_ns))


@pytest.fixture
def running_view(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> SimpleNamespace:
    drawn: "list[tuple[str, tuple[str, str]]]" = []

    def draw_through_the_display_view(
        self: Any, frame_ctx: Any, frame: Any, space: str, display_view: "tuple[str, str]", *_: Any
    ) -> None:
        drawn.append((space, display_view))

    monkeypatch.setattr(display_view_module, "NodeOutputTextureRing", lambda *arguments: object())
    monkeypatch.setattr(
        ocio_gpu.TransformsDrawnFromTheFrame, "draw_through_the_display_view", draw_through_the_display_view
    )
    picture, displayed = PictureInputPin(), RecordingOutputPin()
    each_frame = display_view_module.DisplayViewOfAViewer.__wrapped__(
        ctx=SimpleNamespace(stream_project_directory=str(tmp_path)),
        picture=picture,
        display=ValueInput(DEFAULT_DISPLAY),
        view=ValueInput(DEFAULT_VIEW),
        displayed=displayed,
    )
    not_ready: "list[str]" = []

    def one_frame(space: "str | None") -> Any:
        frame = SimpleNamespace(surface_id="light-1", width=8, height=4, timestamp_ns=11, colour=SimpleNamespace(space=space))
        picture.next_frame = frame
        each_frame(SimpleNamespace(report_not_ready=not_ready.append, report_ready=lambda: None))
        return frame

    return SimpleNamespace(one_frame=one_frame, drawn=drawn, displayed=displayed, not_ready=not_ready)


def test_a_scene_linear_picture_is_drawn_through_the_view_output_transform_draws_it_through(running_view):
    running_view.one_frame("ACEScg")

    assert running_view.drawn == [("ACEScg", (DEFAULT_DISPLAY, DEFAULT_VIEW))]
    assert running_view.displayed.writes == [], "the drawing hands it on"


def test_a_picture_naming_no_colour_space_is_handed_on_as_it_came(running_view):
    frame = running_view.one_frame(None)

    assert running_view.drawn == []
    assert running_view.displayed.writes == [(frame, 11)]


def test_a_picture_already_in_a_display_colour_space_is_handed_on_as_it_came(running_view):
    frame = running_view.one_frame("sRGB - Display")

    assert running_view.drawn == []
    assert running_view.displayed.writes == [(frame, 11)]


def test_a_config_the_project_names_that_does_not_open_says_why_and_hands_nothing_on(running_view, tmp_path: Path):
    (tmp_path / "tatolab-project.json").write_text(json.dumps({"ocio": "colour/missing.ocio"}))

    running_view.one_frame("ACEScg")

    assert running_view.displayed.writes == [] and running_view.drawn == []
    assert running_view.not_ready[-1].startswith("A viewer's display view hands nothing on: there is no OCIO config at")


def test_the_studio_configs_display_colour_spaces_are_display_colour_and_its_scene_spaces_are_not(tmp_path: Path):
    config = open_colour_config(STUDIO_CONFIG, str(tmp_path))

    assert ocio_gpu.is_display_colour(config, "sRGB - Display")
    assert ocio_gpu.is_display_colour(config, "Rec.1886 Rec.709 - Display")
    assert not ocio_gpu.is_display_colour(config, "ACEScg")
    assert not ocio_gpu.is_display_colour(config, "S-Log3 S-Gamut3.Cine")
    assert not ocio_gpu.is_display_colour(config, "Not A Space")


def test_a_frame_drawn_through_the_view_names_the_colour_space_the_listing_says_the_view_writes(tmp_path: Path):
    config = open_colour_config(STUDIO_CONFIG, str(tmp_path))

    assert ocio_gpu.display_colour(config, DEFAULT_DISPLAY, DEFAULT_VIEW).space == "sRGB - Display"


def test_each_node_drawing_through_the_display_view_reports_its_gpu_time_as_its_own():
    assert ocio_gpu.TransformsDrawnFromTheFrame("Output transform", "rgba8_unorm", "output-transform").timing == (
        "output transform"
    )
    assert ocio_gpu.TransformsDrawnFromTheFrame("A viewer's display view", "rgba8_unorm", "viewer-display-view").timing == (
        "viewer display view"
    )
