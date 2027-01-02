# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One Scene Render draws its scene through a second camera pixel for pixel as a Scene Render of its
own draws it through that camera, and the second camera taken away while it plays leaves the first
camera's picture as it was."""

import time
from collections.abc import Callable
from pathlib import Path

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import write_a_one_comp_project_of_a_suite_comp_function
from scene_render_frame_program_probes import STEADY_PICTURE_MARKER
from scene_render_frame_program_projects import (
    FIRST_WIDTH,
    HEIGHT,
    SIDE_CAMERA_EXTENT,
    the_stand_in_scene_through_two_cameras_and_through_the_second_alone,
    write_the_stand_in_scene_seen_from_a_still_camera,
)
from scene_render_frame_program_waits import await_every_preview_surface_kernel

pytestmark = pytest.mark.requires_gpu

PICTURES_REPORTED_TIMEOUT_SECONDS = 600.0
FIRST_SHAPE, SIDE_SHAPE = [HEIGHT, FIRST_WIDTH, 4], [SIDE_CAMERA_EXTENT, SIDE_CAMERA_EXTENT, 4]
#: The reports of a picture after every shader's kernel is ready that may still be of pictures drawn
#: before it, and the one after them that is compared.
REPORTS_COMPARED_FROM = 3


def steady_pictures_by_reader(
    tatolabd: TatolabdUnderTest, shape: "list[int]", past: int, readers: int
) -> "dict[int, str]":
    """The newest steady picture of `shape` each of `readers` nodes reports, by the process it runs
    in, once each has reported `REPORTS_COMPARED_FROM` of them past the first `past` reports."""
    deadline = time.monotonic() + PICTURES_REPORTED_TIMEOUT_SECONDS
    while True:
        reports: "dict[int, list[str]]" = {}
        for reported in tatolabd.marker_payloads(STEADY_PICTURE_MARKER)[past:]:
            assert "failure" not in reported, reported["failure"]
            if reported["shape"] == shape:
                reports.setdefault(reported["pid"], []).append(reported["sha256"])
        if len(reports) >= readers and all(len(each) >= REPORTS_COMPARED_FROM for each in reports.values()):
            return {reader: each[-1] for reader, each in reports.items()}
        assert time.monotonic() < deadline, (
            f"{len(reports)} of {readers} nodes reported pictures of {shape}:\n{tatolabd.recent_stderr()}"
        )
        time.sleep(1.0)


def test_a_second_camera_draws_what_a_scene_render_of_its_own_would_and_leaves_while_it_plays(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", tmp_path: Path
):
    directory = tmp_path / "two-cameras"
    run = write_a_one_comp_project_of_a_suite_comp_function(
        directory, the_stand_in_scene_through_two_cameras_and_through_the_second_alone
    )
    write_the_stand_in_scene_seen_from_a_still_camera(directory, with_a_side_camera=True)
    tatolabd = start_tatolabd_running_project(run)
    project_id = tatolabd.await_the_latest_project_loaded()
    await_every_preview_surface_kernel(tatolabd, PICTURES_REPORTED_TIMEOUT_SECONDS)
    drawn = len(tatolabd.marker_payloads(STEADY_PICTURE_MARKER))

    side = steady_pictures_by_reader(tatolabd, SIDE_SHAPE, drawn, readers=2)
    (first,) = steady_pictures_by_reader(tatolabd, FIRST_SHAPE, drawn, readers=1).values()
    assert len(side) == 2 and len(set(side.values())) == 1, "the side camera's picture, drawn beside another and alone"

    local_api = tatolabd.local_api_client()
    (scene_render,) = [
        node["id"] for node in local_api.graph(project=project_id)["nodes"] if node["name"] == "scene_render"
    ]
    local_api.call_tool(
        "transact",
        {
            "mode": "live",
            "operations": [
                {
                    "operation": "edit_pin_group",
                    "comp": local_api.the_comp_placed_alone(project_id),
                    "node": scene_render,
                    "group": "more_cameras",
                    "edit": {"kind": "remove", "element": 0},
                }
            ],
        },
    )
    left = len(tatolabd.marker_payloads(STEADY_PICTURE_MARKER))
    (first_by_itself,) = steady_pictures_by_reader(tatolabd, FIRST_SHAPE, left, readers=1).values()
    (listed,) = [each for each in local_api.list_open_projects() if each["project_id"] == project_id]
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert first_by_itself == first, "the first camera's picture is the one it drew beside the second"
    assert listed["condition"]["health"] == "healthy", listed
