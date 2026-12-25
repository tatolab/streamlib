# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`tatolab.compositor:PictureSwitcher` switches pictures on the GPU beneath `tatolabd`."""

import time

import numpy
import pytest

import picture_switcher_projects
from alpha_over_compositor_probes import CANVAS_HEIGHT, CANVAS_WIDTH
from picture_switcher_projects import OPAQUE_BLUE, OPAQUE_RED

pytestmark = pytest.mark.requires_gpu

OPAQUE_BLACK = (0, 0, 0, 255)
THE_CHANGE_REACHES_THE_PROBE_TIMEOUT_SECONDS = 30.0


def the_canvas_with(color: "tuple[int, ...]", rows: slice, columns: slice) -> numpy.ndarray:
    canvas = numpy.full((CANVAS_HEIGHT, CANVAS_WIDTH, 4), OPAQUE_BLACK, dtype=numpy.int64)
    canvas[rows, columns] = color
    return canvas


def test_the_live_picture_fits_the_canvas_and_changes_while_the_project_plays(
    start_tatolabd_running_project,
):
    tatolabd = start_tatolabd_running_project(
        picture_switcher_projects.a_wide_red_and_a_tall_blue_picture_into_the_switcher
    )
    project_id = tatolabd.await_the_latest_project_loaded()
    first_report = tatolabd.await_marker("PROBE_RESULT")
    assert "failure" not in first_report, first_report.get("failure")
    a_quarter_down = CANVAS_HEIGHT // 4
    wide_red = the_canvas_with(
        OPAQUE_RED, slice(a_quarter_down, CANVAS_HEIGHT - a_quarter_down), slice(None)
    )
    assert numpy.array_equal(first_report["pixels"], wide_red)

    local_api = tatolabd.local_api_client()
    (switcher_id,) = [
        node["id"]
        for node in local_api.graph(project=project_id)["nodes"]
        if node["type"].endswith(":PictureSwitcher")
    ]
    local_api.call_tool(
        "transact",
        {
            "mode": "live",
            "operations": [
                {
                    "operation": "set_node_input_value",
                    "comp": local_api.the_comp_placed_alone(project_id),
                    "node": switcher_id,
                    "input": "live",
                    "value": 1,
                }
            ],
        },
    )

    beside = (CANVAS_WIDTH - CANVAS_HEIGHT // 2) // 2
    tall_blue = the_canvas_with(OPAQUE_BLUE, slice(None), slice(beside, CANVAS_WIDTH - beside))
    deadline = time.monotonic() + THE_CHANGE_REACHES_THE_PROBE_TIMEOUT_SECONDS
    while not numpy.array_equal(tatolabd.marker_payloads("PROBE_RESULT")[-1]["pixels"], tall_blue):
        assert time.monotonic() < deadline, f"blue never went live:\n{tatolabd.recent_stderr()}"
        time.sleep(0.05)
