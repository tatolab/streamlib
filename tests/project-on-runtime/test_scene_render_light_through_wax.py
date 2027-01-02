# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render lets light from behind through a thin slab of wax, red the most, on a GPU that traces
rays: every kernel and texture it takes is one the engine builds, and the picture shows the light."""

import time
from collections.abc import Callable
from pathlib import Path

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import write_a_one_comp_project_of_a_suite_comp_function
from scene_render_light_through_wax_projects import two_slabs_lit_from_behind, write_the_slabs

pytestmark = pytest.mark.requires_gpu

LIGHT_COMES_THROUGH_WITHIN_SECONDS = 300.0


def test_light_from_behind_comes_through_wax_and_not_through_paint(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", tmp_path: Path
):
    run = write_a_one_comp_project_of_a_suite_comp_function(tmp_path / "project", two_slabs_lit_from_behind)
    write_the_slabs(tmp_path / "project")
    tatolabd = start_tatolabd_running_project(run)
    tatolabd.await_the_latest_project_loaded()

    deadline = time.monotonic() + LIGHT_COMES_THROUGH_WITHIN_SECONDS
    while True:
        reported = tatolabd.marker_payloads("PROBE_RESULT")
        for each in reported:
            assert "failure" not in each, each["failure"]
            if "ray_tracing_unavailable" in each:
                pytest.skip(each["ray_tracing_unavailable"])
        if reported and reported[-1]["left"][0] > 40.0:
            break
        assert time.monotonic() < deadline, f"no light came through the wax: {reported[-3:]}\n{tatolabd.recent_stderr()}"
        time.sleep(1.0)

    red, green, blue = reported[-1]["left"]
    assert red > green > blue, "red travels the farthest"
    assert max(reported[-1]["right"]) < 2.0, "paint stays as dark as its unlit side"
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
