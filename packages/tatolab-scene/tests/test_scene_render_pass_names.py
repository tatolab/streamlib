# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A pass drawing surfaces is named by the materials it draws, which a scene file names as it likes, and
the graph shows all of them under one timing."""

from __future__ import annotations

import pytest

from tatolab.scene.scene_render_pass_names import (
    FAR_SIDES_OF_THE_GLASS_PASS,
    LIGHT_BEHIND_THE_GLASS_PASS,
    SOLID_PARTS_OF_CUT_OUTS_PASS,
    SURFACES_TIMING,
    WAITING_FOR_THEIR_SHADERS_PASS,
    names_of_materials,
    pass_drawing,
    timing_of_the_pass,
)
from tatolab.scene.scene_render_timings import SCENE_RENDER_TIMED_PARTS


def test_a_material_goes_by_its_own_name_and_by_its_path_where_another_has_that_name():
    paths = ["/World/Looks/Chrome", "/Car/Looks/Paint", "/World/Looks/Paint", "", "/World/Looks/Chrome"]
    assert names_of_materials(paths) == {
        "/World/Looks/Chrome": "Chrome",
        "/Car/Looks/Paint": "/Car/Looks/Paint",
        "/World/Looks/Paint": "/World/Looks/Paint",
        "": "none",
    }


def test_materials_of_one_name_deep_in_the_stage_are_told_apart_by_the_end_of_their_paths():
    deep = "/World" + "/AFolderNamedAtLength" * 4
    (first, second) = names_of_materials([f"{deep}/Door/Paint", f"{deep}/Roof/Paint"]).values()
    assert first.startswith("…") and first.endswith("/Door/Paint") and second.endswith("/Roof/Paint")
    assert pass_drawing([first]) == f"material: {first}"


def test_what_a_scene_file_names_a_material_that_does_not_print_is_left_out():
    named = names_of_materials(["/Looks/Red\n\x1b[31m\u202e\x00", "/Looks/\x07"])
    assert list(named.values()) == ["Red[31m", "none"]


@pytest.mark.parametrize(
    ("materials", "name"),
    [
        (["Chrome"], "material: Chrome"),
        (["Chrome", "Brass"], "material: Chrome, Brass"),
        ([f"Panel{number}" for number in range(12)], "material: Panel0, Panel1, Panel2, Panel3, Panel4 and 7 more"),
        (["x" * 90], "material: " + "x" * 54),
        (["é" * 90, "Brass"], "material: " + "é" * 21 + " and 1 more"),
        ([], WAITING_FOR_THEIR_SHADERS_PASS),
    ],
)
def test_a_pass_names_as_many_of_its_materials_as_a_recording_keeps_of_a_name(materials: "list[str]", name: str):
    assert pass_drawing(materials) == name
    assert len(name.encode()) <= 64


def test_the_graph_shows_every_pass_of_the_surfaces_as_one_timing_and_no_other_pass_with_them():
    surfaces = [
        pass_drawing(["Chrome"]), pass_drawing([]), LIGHT_BEHIND_THE_GLASS_PASS, FAR_SIDES_OF_THE_GLASS_PASS,
        SOLID_PARTS_OF_CUT_OUTS_PASS,
    ]
    assert {timing_of_the_pass(name) for name in surfaces} == {SURFACES_TIMING}
    assert timing_of_the_pass(pass_drawing(["color"])) == SURFACES_TIMING, "a material named as a pass is not that pass"
    assert [timing_of_the_pass(name) for name in SCENE_RENDER_TIMED_PARTS] == list(SCENE_RENDER_TIMED_PARTS)
