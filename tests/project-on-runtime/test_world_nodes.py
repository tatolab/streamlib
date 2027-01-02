# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Two World nodes of one comp keep their own time and rules on `tatolabd`, and one whose steps take
longer than a tick slows itself alone."""

from collections.abc import Callable
from pathlib import Path

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import write_a_one_comp_project_of_a_suite_comp_function
from scene_render_stepped_stand_in_scene import write_the_stand_in_scene
from world_projects import (
    SECONDS_A_STALLING_STEP_TAKES,
    a_steady_world_beside_one_that_stalls,
    write_the_rules_of_the_worlds,
)

pytestmark = pytest.mark.requires_gpu

WATCHED_TIMEOUT_SECONDS = 180.0


def test_a_world_that_stalls_holds_up_neither_the_world_beside_it_nor_what_reads_both(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]", tmp_path: Path
):
    directory = tmp_path / "two-worlds"
    run = write_a_one_comp_project_of_a_suite_comp_function(directory, a_steady_world_beside_one_that_stalls)
    write_the_stand_in_scene(directory)
    write_the_rules_of_the_worlds(directory)
    tatolabd = start_tatolabd_running_project(run)
    seen = tatolabd.await_marker("PROBE_RESULT", timeout=WATCHED_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert seen["stalling_steps"] <= seen["seconds"] / SECONDS_A_STALLING_STEP_TAKES + 1, seen
    # Half of its 120 a second, as a busy machine drops what it has no time to catch up.
    assert seen["steady_steps"] > 60 * seen["seconds"], seen
    assert seen["looks"] > 4 * seen["stalling_steps"], seen
    assert 3 <= seen["hits"] <= seen["score"], seen
    # A placement is how far the Box has gone from where its points are drawn, which is on the Floor: it
    # lies there or jumps at 2 a second.
    assert -0.02 < seen["placed"]["/World/Box"][7] < 2.0**2 / (2 * 9.81) + 0.02, seen
    assert "/World/Pillar" in seen["placed"], seen
