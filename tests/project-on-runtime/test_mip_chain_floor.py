# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A mip-chained texture drawn, filled and sampled from Python.

A fine checkerboard floor seen at a grazing angle is the case a mip chain
exists for: through the chain, with a trilinear anisotropic sampler, its far
rows come out an even gray; read from level 0 alone they alias into noise.
Each probe runs in its own node interpreter and reports one
`MARKER:PROBE_RESULT` JSON line.
"""

from collections.abc import Callable

import pytest

import mip_chain_floor_projects
from runtime_process_under_test import RuntimeProcessUnderTest


def run_probe(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]", project
) -> dict:
    """One project, one observation dict, or a failure carrying the probe's own
    traceback."""
    tatolabd = start_tatolabd_running_project(project)
    observation = tatolabd.await_marker("PROBE_RESULT")
    # The test's runtimes share one machine root, and a runtime opens every
    # project the root records at its start: forgotten, this probe's project
    # would load again beside the next probe's and could report in its place.
    local_api = tatolabd.local_api_client()
    for project_directory in sorted(
        {
            listed["location"]["project_directory"]
            for listed in local_api.list_open_projects()
            if listed["location"]
        }
    ):
        removal = local_api.call_tool(
            "remove_project", {"project_directory": project_directory}
        )
        local_api.project_action_once_ended(removal["action"])
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert isinstance(observation, dict), (
        f"no parseable probe result:\n{tatolabd.stderr_text}"
    )
    if "failure" in observation:
        pytest.fail(
            f"the probe raised in its node interpreter:\n{observation['failure']}"
        )
    return observation


@pytest.mark.requires_gpu
def test_a_python_drawn_checkerboard_floor_is_an_even_gray_far_away_through_its_chain(
    start_tatolabd_running_project,
):
    """The far rows through the filled chain are halfway between the checks
    and even; the same rows from level 0 alone are noise, which is what proves
    the chain, not the scene, made them even."""
    filtered = run_probe(
        start_tatolabd_running_project,
        mip_chain_floor_projects.floor_through_the_chain_read_downstream,
    )
    aliased = run_probe(
        start_tatolabd_running_project,
        mip_chain_floor_projects.floor_from_level_zero_read_downstream,
    )

    assert filtered["shape"][:2] == [256, 256], filtered["shape"]
    for row, (mean, deviation) in enumerate(
        zip(filtered["far_row_red_means"], filtered["far_row_red_deviations"]), start=66
    ):
        assert deviation < 3.0, (
            f"far row {row} through the chain deviates by {deviation:.2f}"
        )
        assert abs(mean - 127.5) < 8.0, (
            f"far row {row} through the chain has mean {mean:.2f}"
        )

    filtered_deviation = sum(filtered["far_row_red_deviations"]) / len(
        filtered["far_row_red_deviations"]
    )
    aliased_deviation = sum(aliased["far_row_red_deviations"]) / len(
        aliased["far_row_red_deviations"]
    )
    assert aliased_deviation > 6.0 and aliased_deviation > 4.0 * max(
        filtered_deviation, 0.5
    ), (
        f"the far rows from level 0 alone deviate by {aliased_deviation:.2f} on average "
        f"(through the chain: {filtered_deviation:.2f}); they must alias into noise"
    )


@pytest.mark.requires_gpu
def test_a_fill_sampler_or_level_draw_that_cannot_be_is_refused_by_name(
    start_tatolabd_running_project,
):
    observed = run_probe(
        start_tatolabd_running_project,
        mip_chain_floor_projects.mip_chain_refusal_probe_alone,
    )

    assert "has one mip level" in observed["fill_of_one_level"], observed[
        "fill_of_one_level"
    ]
    assert "never been written" in observed["fill_never_written"], observed[
        "fill_never_written"
    ]
    refusal = observed["sampler_for_an_undeclared_binding"]
    assert "wall_texture" in refusal and "do not declare" in refusal, refusal
    refusal = observed["anisotropy_no_device_serves"]
    assert "anisotropy 3" in refusal, refusal
    refusal = observed["levels_for_fewer_targets"]
    assert "names 2 levels for 1 color targets" in refusal, refusal
