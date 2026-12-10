# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The Colour transform converts a picture between colour spaces, takes it through a display and
view, or gives it a look, from an OCIO config: OCIO's own transform, read from the colour space
the picture names, handing on a float picture that names the one it is in."""

from __future__ import annotations

from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import PyOpenColorIO as OCIO
import pytest

from core_nodes import colour_grade, colour_transform
from core_nodes.colour_transform import ColourTransform, colour_transform_of, config_named
from core_nodes.output_transform import STUDIO_CONFIG
from test_colour_grade import NamingTextureRing, PictureInputPin, RecordingOutputPin, ValueInput
from test_output_transform import RequestingGpu


@pytest.fixture
def studio() -> Any:
    return OCIO.Config.CreateFromFile(STUDIO_CONFIG)


def applied(config: Any, transform: Any, rgb: "list[float]") -> "list[float]":
    values = numpy.array(rgb, dtype=numpy.float32)
    config.getProcessor(transform).getDefaultCPUProcessor().applyRGB(values)
    return values.tolist()


def test_converting_linear_rec709_to_acescg_is_occios_own_conversion_and_names_acescg(studio):
    transform, named = colour_transform_of(studio, "colour space", "Linear Rec.709 (sRGB)", "ACEScg", "", "", "")

    assert named == "ACEScg"
    assert (transform.getSrc(), transform.getDst()) == ("Linear Rec.709 (sRGB)", "ACEScg")
    red = applied(studio, transform, [1.0, 0.0, 0.0])
    assert red[0] < 1.0 and red[1] > 0.0, "pure Rec.709 red sits inside ACEScg's wider gamut"


def test_a_display_and_view_names_the_displays_colour_space_and_a_look_its_destination(studio):
    _, displayed = colour_transform_of(
        studio, "display and view", "ACEScg", "", "sRGB - Display", "ACES 2.0 - SDR 100 nits (Rec.709)", ""
    )
    assert displayed == "sRGB - Display"
    with pytest.raises(ValueError, match="the config has no look 'Teal'; it has"):
        colour_transform_of(studio, "look", "ACEScg", "ACEScg", "", "", "Teal")


def test_a_name_the_config_does_not_hold_names_what_it_holds(studio):
    with pytest.raises(ValueError, match="the config has no colour space 'Rec.709 Log'; it has .*ACEScg.* and 37 more"):
        colour_transform_of(studio, "colour space", "Rec.709 Log", "ACEScg", "", "", "")


def test_a_config_is_a_built_in_by_name_or_a_file_in_the_project(tmp_path: Path):
    assert config_named(STUDIO_CONFIG, str(tmp_path)).getColorSpace("ACEScg") is not None
    (tmp_path / "colour").mkdir()
    raw = OCIO.Config.CreateRaw()
    (tmp_path / "colour" / "config.ocio").write_text(raw.serialize())
    assert config_named("colour/config.ocio", str(tmp_path)).getColorSpace("raw") is not None
    with pytest.raises(ValueError, match="there is no OCIO config at"):
        config_named("colour/missing.ocio", str(tmp_path))


@pytest.fixture
def running_node(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> SimpleNamespace:
    monkeypatch.setattr(colour_transform, "NodeOutputTextureRing", NamingTextureRing)
    monkeypatch.setattr(colour_grade.TextureToWrite, "of_texture", staticmethod(lambda texture, colour: (texture, colour)))
    gpu = RequestingGpu()
    picture, changed = PictureInputPin(), RecordingOutputPin()
    inputs = {
        "change": ValueInput("colour space"),
        "source": ValueInput(""),
        "destination": ValueInput("ACEScg"),
        "display": ValueInput("sRGB - Display"),
        "view": ValueInput("ACES 2.0 - SDR 100 nits (Rec.709)"),
        "look": ValueInput(""),
        "config": ValueInput(STUDIO_CONFIG),
    }
    each_frame = ColourTransform.__wrapped__(
        ctx=SimpleNamespace(stream_project_directory=str(tmp_path)), picture=picture, changed=changed, **inputs
    )
    not_ready: "list[str]" = []

    def one_frame(space: "str | None" = None) -> None:
        picture.next_frame = SimpleNamespace(
            surface_id="light-1", width=64, height=36, timestamp_ns=7, colour=SimpleNamespace(space=space)
        )
        each_frame(
            SimpleNamespace(
                gpu_limited_access=gpu,
                report_timing=lambda name, ms: None,
                report_not_ready=not_ready.append,
                report_ready=lambda: None,
            )
        )

    return SimpleNamespace(one_frame=one_frame, gpu=gpu, changed=changed, inputs=inputs, not_ready=not_ready)


def test_once_built_it_hands_on_a_float_picture_naming_the_destination(running_node):
    running_node.one_frame("Linear Rec.709 (sRGB)")
    assert running_node.changed.writes == []
    (request,) = running_node.gpu.requests
    assert request.arguments["color_attachment_formats"] == ["rgba16_float"]

    running_node.gpu.build_them_all()
    running_node.one_frame("Linear Rec.709 (sRGB)")

    ((output, colour), timestamp) = running_node.changed.writes[0]
    assert (output, timestamp, colour.space) == ("output-64x36", 7, "ACEScg")


def test_a_source_set_reads_the_picture_as_that_space_whatever_it_names(running_node, monkeypatch: pytest.MonkeyPatch):
    asked: "list[str]" = []
    real = colour_transform.colour_transform_of
    monkeypatch.setattr(
        colour_transform,
        "colour_transform_of",
        lambda config, change, source, *rest: asked.append(source) or real(config, change, source, *rest),
    )
    running_node.one_frame("ACEScg")
    running_node.inputs["source"].value = "sRGB - Texture"
    running_node.one_frame("ACEScg")

    assert asked == ["ACEScg", "sRGB - Texture"]


def test_a_missing_config_says_where_it_looked_and_hands_nothing_on(running_node):
    running_node.inputs["config"].value = "colour/config.ocio"
    running_node.one_frame("ACEScg")

    assert running_node.changed.writes == []
    assert running_node.not_ready[-1].startswith("Colour transform hands nothing on: there is no OCIO config at")
