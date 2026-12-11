# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A project names its OpenColorIO config in `tatolab-project.json`, OCIO's ACES studio config
where it names none; a colour node follows it without restarting, and the runtime's listing entry
prints what it offers by name."""

from __future__ import annotations

import json
import os
from pathlib import Path

import pytest

from tatolab.stream import colour_config
from tatolab.stream._colour_config_listing_entry import the_listing_of_the_projects_colour_config
from tatolab.stream.colour_config import (
    STUDIO_CONFIG,
    FollowedColourConfig,
    colour_config_file,
    the_projects_colour_config,
)

OCIO = pytest.importorskip("PyOpenColorIO")


def a_project_naming(project: Path, config: "str | None") -> None:
    project.mkdir(parents=True, exist_ok=True)
    named = {} if config is None else {"ocio": config}
    (project / "tatolab-project.json").write_text(json.dumps({"name": "colour", **named}))


def a_config_file_with_a_look(path: Path) -> Path:
    config = OCIO.Config.CreateRaw()
    lin = OCIO.ColorSpace(name="lin", family="Utility", encoding="scene-linear")
    config.addColorSpace(lin)
    config.addLook(OCIO.Look(name="Warm", processSpace="lin"))
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(config.serialize())
    return path


def later(path: Path) -> None:
    os.utime(path, (path.stat().st_atime, path.stat().st_mtime + 5))


def test_a_project_naming_no_config_takes_the_studio_config(tmp_path: Path):
    a_project_naming(tmp_path, None)
    assert the_projects_colour_config(str(tmp_path)).name == STUDIO_CONFIG
    assert the_projects_colour_config(str(tmp_path / "not-a-project")).name == STUDIO_CONFIG


def test_a_config_file_is_known_by_its_change_time_and_a_path_leaving_the_project_is_refused(tmp_path: Path):
    a_config_file_with_a_look(tmp_path / "colour" / "config.ocio")
    a_project_naming(tmp_path, "colour/config.ocio")

    named = the_projects_colour_config(str(tmp_path))
    assert named.name == "colour/config.ocio" and named.changed_at is not None
    assert colour_config_file(STUDIO_CONFIG, str(tmp_path)) is None
    with pytest.raises(ValueError, match="is not inside the project"):
        colour_config_file("../elsewhere.ocio", str(tmp_path))


def test_a_followed_config_is_opened_again_once_the_project_names_another(tmp_path: Path, monkeypatch):
    a_project_naming(tmp_path, None)
    opened: "list[str]" = []
    real = colour_config.open_colour_config
    monkeypatch.setattr(colour_config, "open_colour_config", lambda name, project: opened.append(name) or real(name, project))
    followed = FollowedColourConfig(str(tmp_path))

    first, studio = followed.opened()
    again, _ = followed.opened()
    assert first == again == (STUDIO_CONFIG, None) and opened == [STUDIO_CONFIG]
    assert studio.getColorSpace("ACEScg") is not None

    a_config_file_with_a_look(tmp_path / "colour" / "config.ocio")
    a_project_naming(tmp_path, "colour/config.ocio")
    later(tmp_path / "tatolab-project.json")
    known_by, project_config = followed.opened()
    assert known_by[0] == "colour/config.ocio" and project_config.getColorSpace("lin") is not None

    later(tmp_path / "colour" / "config.ocio")
    followed.opened()
    assert opened == [STUDIO_CONFIG, "colour/config.ocio", "colour/config.ocio"], "opened again once its file changed"


def test_a_followed_config_that_does_not_open_says_why_once(tmp_path: Path, monkeypatch):
    broken = tmp_path / "colour" / "config.ocio"
    broken.parent.mkdir(parents=True)
    broken.write_text("ocio_profile_version: 2\nnot: a config\n")
    a_project_naming(tmp_path, "colour/config.ocio")
    opened: "list[str]" = []
    real = colour_config.open_colour_config
    monkeypatch.setattr(colour_config, "open_colour_config", lambda name, project: opened.append(name) or real(name, project))
    followed = FollowedColourConfig(str(tmp_path))

    for _ in range(2):
        with pytest.raises(ValueError, match="does not open"):
            followed.opened()
    assert len(opened) == 1


def test_the_listing_entry_prints_what_the_studio_config_offers_by_name_and_family(tmp_path: Path):
    a_project_naming(tmp_path, None)

    document = the_listing_of_the_projects_colour_config(str(tmp_path))

    assert document["ocio"] == STUDIO_CONFIG
    listing = document["listing"]
    spaces = {space["name"]: space for space in listing["colour_spaces"]}
    assert spaces["ACEScg"]["category"] == "ACES" and spaces["ACEScg"]["encoding"] == "scene-linear"
    assert "Linear Rec.709 (sRGB)" in spaces
    displays = {display["name"]: display["views"] for display in listing["displays"]}
    assert "ACES 2.0 - SDR 100 nits (Rec.709)" in displays["sRGB - Display"]
    (srgb,) = [display for display in listing["displays"] if display["name"] == "sRGB - Display"]
    assert srgb["colour_space_of_each_view"]["ACES 2.0 - SDR 100 nits (Rec.709)"] == "sRGB - Display"
    assert set(srgb["colour_space_of_each_view"]) == set(srgb["views"])
    assert listing["default_display"] == "sRGB - Display"
    assert json.loads(json.dumps(document)) == document, "it prints as JSON"


def test_the_listing_entry_lists_the_projects_own_config_or_says_why_it_does_not_open(tmp_path: Path):
    a_config_file_with_a_look(tmp_path / "colour" / "config.ocio")
    a_project_naming(tmp_path, "colour/config.ocio")
    listing = the_listing_of_the_projects_colour_config(str(tmp_path))["listing"]
    assert listing["looks"] == [{"name": "Warm", "process_space": "lin"}]

    a_project_naming(tmp_path, "colour/missing.ocio")
    assert the_listing_of_the_projects_colour_config(str(tmp_path)) == {
        "ocio": "colour/missing.ocio",
        "failed_because": f"there is no OCIO config at {(tmp_path / 'colour' / 'missing.ocio').resolve()}",
    }


def test_the_listing_is_what_the_runtime_answers_as_list_colour_spaces(tmp_path: Path):
    contract = Path(__file__).resolve().parents[3] / "runtime/streamlib-control-contract/contract.json"
    schemas = json.loads(contract.read_text())["components"]["schemas"]
    a_project_naming(tmp_path, None)
    document = the_listing_of_the_projects_colour_config(str(tmp_path))
    answer = {"ocio": document["ocio"], **document["listing"]}

    def holds_the_fields_of(value: "dict[str, object]", schema_name: str) -> None:
        schema = schemas[schema_name]
        assert set(schema["required"]) <= set(value) <= set(schema["properties"]), schema_name

    holds_the_fields_of(answer, "ListColourSpacesToolResult")
    for space in answer["colour_spaces"]:
        holds_the_fields_of(space, "ColourSpaceInAnOcio")
    for display in answer["displays"]:
        holds_the_fields_of(display, "DisplayInAnOcio")
    for look in answer["looks"]:
        holds_the_fields_of(look, "LookInAnOcio")
