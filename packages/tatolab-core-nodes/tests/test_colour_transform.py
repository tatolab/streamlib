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

from tatolab.stream import colour_config, ocio_gpu
from tatolab.stream.colour_config import STUDIO_CONFIG
from tatolab.stream.colour_config import open_colour_config as config_named
from tatolab.stream._node_declaration import NODE_DECLARATION_INPUT_PORTS_STAMP

from core_nodes import colour_grade, colour_transform
from core_nodes.colour_transform import ColourTransform, colour_transform_of
from test_colour_grade import NamingTextureRing, PictureInputPin, RecordingOutputPin, ValueInput
from test_output_transform import RequestingGpu


@pytest.fixture
def studio() -> Any:
    return OCIO.Config.CreateFromFile(STUDIO_CONFIG)


def applied(config: Any, transform: Any, rgb: "list[float]") -> "list[float]":
    values = numpy.array(rgb, dtype=numpy.float32)
    config.getProcessor(transform).getDefaultCPUProcessor().applyRGB(values)
    return values.tolist()


def test_converting_linear_rec709_to_acescg_is_ocios_own_conversion_and_names_acescg(studio):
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
        "config": ValueInput(""),
    }
    each_frame = ColourTransform.__wrapped__(
        ctx=SimpleNamespace(stream_project_directory=str(tmp_path)), picture=picture, changed=changed, **inputs
    )
    not_ready: "list[str]" = []

    def one_frame(space: "str | None" = None, range: "str | None" = None) -> None:
        picture.next_frame = SimpleNamespace(
            surface_id="light-1", width=64, height=36, timestamp_ns=7, colour=SimpleNamespace(space=space, range=range)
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


def a_project_config_with_a_look(path: Path) -> Path:
    """A config of two colour spaces and a look, `Warm`, that lifts red by a CDL slope in `lin`."""
    config = OCIO.Config.CreateRaw()
    lin = OCIO.ColorSpace(name="lin")
    config.addColorSpace(lin)
    log = OCIO.ColorSpace(name="log")
    log.setTransform(OCIO.LogTransform(base=2.0), OCIO.COLORSPACE_DIR_FROM_REFERENCE)
    config.addColorSpace(log)
    warm = OCIO.Look(name="Warm", processSpace="lin", transform=OCIO.CDLTransform(slope=[1.5, 1.0, 1.0]))
    config.addLook(warm)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(config.serialize())
    return path


def test_a_look_the_config_holds_is_applied_and_ends_in_the_destination(tmp_path: Path):
    config = config_named(str(a_project_config_with_a_look(tmp_path / "colour" / "config.ocio").relative_to(tmp_path)), str(tmp_path))
    transform, named = colour_transform_of(config, "look", "lin", "lin", "", "", "Warm")

    assert named == "lin"
    assert (transform.getSrc(), transform.getDst(), transform.getLooks()) == ("lin", "lin", "Warm")
    assert applied(config, transform, [0.5, 0.5, 0.5]) == pytest.approx([0.75, 0.5, 0.5])


def test_a_config_path_that_leaves_the_project_is_refused(tmp_path: Path):
    a_project_config_with_a_look(tmp_path / "elsewhere.ocio")
    with pytest.raises(ValueError, match="is not inside the project"):
        config_named("../elsewhere.ocio", str(tmp_path / "project"))


def test_each_input_that_changes_the_transform_asks_for_a_new_one_and_names_its_space(running_node):
    running_node.one_frame("Linear Rec.709 (sRGB)")
    running_node.gpu.build_them_all()
    running_node.one_frame("Linear Rec.709 (sRGB)")
    running_node.inputs["destination"].value = "ACES2065-1"
    running_node.one_frame("Linear Rec.709 (sRGB)")
    running_node.gpu.build_them_all()
    running_node.one_frame("Linear Rec.709 (sRGB)")

    assert len(running_node.gpu.requests) == 2, "a new destination is a new transform"
    assert [colour.space for (_, colour), _ in running_node.changed.writes] == ["ACEScg", "ACES2065-1"]
    running_node.inputs["change"].value = "display and view"
    running_node.one_frame("Linear Rec.709 (sRGB)")
    running_node.inputs["view"].value = "Un-tone-mapped"
    running_node.one_frame("Linear Rec.709 (sRGB)")
    assert len(running_node.gpu.requests) == 4, "a change and a view are each part of the transform"


def test_every_transform_it_asks_for_reads_the_picture_as_premultiplied(running_node):
    running_node.one_frame("ACEScg")

    (request,) = running_node.gpu.requests
    assert "picture = float4(picture.rgb / coverage, 1.0);" in request.arguments["fragment_source"]


def test_a_colour_space_the_runtime_cannot_name_is_handed_on_naming_none_and_said_once(
    running_node, monkeypatch: pytest.MonkeyPatch, tmp_path: Path
):
    a_project_config_with_a_look(tmp_path / "colour" / "config.ocio")
    running_node.inputs["config"].value = "colour/config.ocio"
    running_node.inputs["destination"].value = "log"
    warnings: "list[str]" = []
    monkeypatch.setattr(ocio_gpu.log, "warning", warnings.append)
    written: "list[Any]" = []

    def write(texture: Any, timestamp_ns: "int | None" = None) -> None:
        (_, colour) = texture
        if colour.space is not None:
            raise ValueError(f"no colour space named {colour.space!r}")
        written.append(colour)

    running_node.changed.write = write
    for _ in range(3):
        running_node.one_frame("lin")
        running_node.gpu.build_them_all()

    assert [colour.space for colour in written] == [None, None]
    assert warnings == ["Colour transform hands its picture on naming no colour space: the runtime cannot name 'log'"]


def test_a_config_that_does_not_open_is_read_once_until_its_file_changes(running_node, tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    import os

    broken = tmp_path / "colour" / "config.ocio"
    broken.parent.mkdir()
    broken.write_text("ocio_profile_version: 2\nnot: a config\n")
    opened: "list[str]" = []
    real = colour_config.open_colour_config
    monkeypatch.setattr(colour_config, "open_colour_config", lambda name, project: opened.append(name) or real(name, project))
    running_node.inputs["config"].value = "colour/config.ocio"
    running_node.one_frame("ACEScg")
    running_node.one_frame("ACEScg")
    assert len(opened) == 1 and "does not open" in running_node.not_ready[-1]

    a_project_config_with_a_look(broken)
    os.utime(broken, (broken.stat().st_atime, broken.stat().st_mtime + 5))
    running_node.inputs["source"].value = "lin"
    running_node.inputs["destination"].value = "lin"
    running_node.one_frame("ACEScg")
    assert len(opened) == 2, "read again once the file changed"


def test_with_no_config_of_its_own_it_follows_the_projects_without_restarting(running_node, tmp_path: Path):
    import json
    import os

    running_node.inputs["source"].value = "ACEScg"
    running_node.one_frame("ACEScg")
    a_project_config_with_a_look(tmp_path / "colour" / "config.ocio")
    project_file = tmp_path / "tatolab-project.json"
    project_file.write_text(json.dumps({"ocio": "colour/config.ocio"}))
    os.utime(project_file, (project_file.stat().st_atime, project_file.stat().st_mtime + 5))
    running_node.inputs["source"].value = "lin"
    running_node.inputs["destination"].value = "log"
    running_node.one_frame("ACEScg")
    running_node.gpu.build_them_all()
    running_node.one_frame("ACEScg")

    assert len(running_node.gpu.requests) == 2, "the studio config's transform, then the project's"
    assert [colour.space for (_, colour), _ in running_node.changed.writes] == ["log"], "a space only the project's config holds"


def test_a_log_picture_decoded_from_video_levels_gets_a_transform_of_its_own_taking_it_back_to_its_codes(running_node):
    running_node.one_frame("S-Log3 S-Gamut3.Cine", "full")
    running_node.one_frame("S-Log3 S-Gamut3.Cine", "limited")

    full, limited = running_node.gpu.requests
    assert full.arguments["fragment_source"] != limited.arguments["fragment_source"], (
        "the limited-range picture's transform first takes it back to its recorded code values"
    )


def test_each_input_naming_something_in_the_config_says_which_kind_of_name_it_takes():
    controls = {
        port["name"]: port["pin_declaration"].get("annotations", {}).get("control")
        for port in getattr(ColourTransform, NODE_DECLARATION_INPUT_PORTS_STAMP)
    }
    assert {name: controls[name] for name in ("source", "destination", "display", "view", "look")} == {
        "source": "ocio_colour_space",
        "destination": "ocio_colour_space",
        "display": "ocio_display",
        "view": "ocio_view",
        "look": "ocio_look",
    }
