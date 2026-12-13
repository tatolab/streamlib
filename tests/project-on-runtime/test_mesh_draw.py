# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A mesh drawn from a Python node the way a scene renderer draws one.

A cube out of vertex and index buffers the node made, placed by a model, view
and projection transform in push constants, culled and depth tested into a
color and a depth target: its three near faces show and its back faces do
not. Deformed each frame the GPU way, by an offset the node writes into a
tensor that the vertex stage reads as a storage buffer, it moves with its
geometry buffers left as they were made.
"""

from collections.abc import Callable

import pytest

import mesh_draw_projects
from mesh_draw_probes import NATURAL_TORCH_DEVICE_TYPE, TRANSPARENT_BLACK_RGBA
from runtime_process_under_test import RuntimeProcessUnderTest

pytestmark = pytest.mark.requires_gpu


def run_probe(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]", project
) -> dict:
    """The probe's one report, or a failure carrying its own traceback."""
    tatolabd = start_tatolabd_running_project(project)
    observation = tatolabd.await_marker("PROBE_RESULT")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert isinstance(observation, dict), f"no parseable probe result:\n{tatolabd.stderr_text}"
    if "failure" in observation:
        pytest.fail(f"the probe raised in its node interpreter:\n{observation['failure']}")
    if "torch_device_unavailable" in observation:
        pytest.skip(f"no torch device on this rig: {observation['torch_device_unavailable']}")
    return observation


def test_a_python_node_draws_a_culled_depth_tested_cube_with_its_back_faces_hidden(
    start_tatolabd_running_project,
):
    """The near faces and the cleared background, nothing else. Culling alone
    and the depth test alone each hide the back faces, and with neither a back
    face drawn later shows, so the result discriminates."""
    observed = run_probe(
        start_tatolabd_running_project, mesh_draw_projects.depth_tested_cube_draw_probe_alone
    )

    assert len(observed["near_faces"]) == 3, observed
    assert observed["culled_and_depth_tested"] == sorted(
        [*observed["near_faces"], TRANSPARENT_BLACK_RGBA]
    ), observed
    for alone in ("culled", "depth_tested"):
        assert not any(color in observed[alone] for color in observed["back_faces"]), (
            alone,
            observed,
        )
    assert any(color in observed["neither"] for color in observed["back_faces"]), observed


@pytest.mark.rig_only_capability(reason="CUDA")
def test_a_tensor_written_each_frame_moves_the_cube_its_vertex_stage_reads_it_in(
    start_tatolabd_running_project,
):
    """One tensor, written with a new offset before each of two draws of the
    same geometry buffers: the cube moves from the left of the frame to its
    right, still showing only its near faces."""
    observed = run_probe(
        start_tatolabd_running_project, mesh_draw_projects.tensor_deformed_cube_draw_probe_alone
    )

    assert observed["binding_names"] == ["deformation"], observed
    assert observed["tensor_device"].startswith(NATURAL_TORCH_DEVICE_TYPE), observed
    left, right = observed["frames"]
    assert left["mean_column"] is not None and right["mean_column"] is not None, observed
    assert right["mean_column"] - left["mean_column"] > 16, (
        f"the cube moved from column {left['mean_column']} to {right['mean_column']}"
    )
    for frame in (left, right):
        assert set(map(tuple, frame["colors"])) <= {
            *map(tuple, observed["near_faces"]),
            tuple(TRANSPARENT_BLACK_RGBA),
        }, frame
