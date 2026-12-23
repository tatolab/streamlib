# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""An ordinary Python node that reports work it does on a thread of its own, read from `graph`.

The node imports nothing but the public SDK. It keeps running, ready, while the graph shows its
work under way, done and failed, and work it left unfinished goes when its process does.
"""

from __future__ import annotations

import time
from collections.abc import Callable
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from runtime_process_under_test import ENGINE_STARTED_LOG_LINE
from project_runs_on_tatolabd import TatolabRunOfAProject

pytestmark = pytest.mark.requires_gpu

#: A cold spawn and import, the work, one restart, and room for a loaded rig.
WORK_SEEN_AND_GONE_TIMEOUT_SECONDS = 60.0

WORKING_NODES_SOURCE = '''\
"""A node that works in the background, and whose process dies once while it does."""

import os
import pathlib
import threading
import time
from typing import Callable

from tatolab.sdk import OutputPin, RuntimeContextFullAccess, RuntimeContextLimitedAccess, Trigger, node


@node(execution="continuous", interval_ms=10)
def WorksInTheBackground(
    *,
    nothing_to_downstream: OutputPin[Trigger],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reports three pieces of work from a thread, then dies the first time a file says to."""

    project = pathlib.Path(ctx.project_directory)

    def work() -> None:
        if (project / "died-once").exists():
            return
        ctx.report_background_work("Converting sky.exr", share_done=0.25)
        ctx.report_background_work_done("Reading sky.exr")
        ctx.report_background_work_failed("Fetching stars.exr", "the server is gone")
        while not (project / "die").exists():
            time.sleep(0.05)
        (project / "died-once").touch()
        os._exit(3)

    threading.Thread(target=work, daemon=True).start()

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        pass

    return each_frame
'''

WORKING_PROJECT_SOURCE = '''\
from tatolab.sdk import CompBuilder, graph_generator

from nodes.working import WorksInTheBackground


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    comp_builder.add(WorksInTheBackground, name="works-in-the-background")
'''


def test_an_ordinary_nodes_background_work_shows_on_it_while_it_runs_and_goes_with_its_process(
    make_tatolab_project: "Callable[..., Any]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    """The graph carries all three pieces on a node that reads `Running` and ready, and none once
    the node's process died and a new one runs that reported none.

    Fail-without-fix: the node's context has no `report_background_work`, or the work the dead
    process left stays on the node.
    """
    project_directory = make_tatolab_project(
        {
            "nodes/__init__.py": "",
            "nodes/working.py": WORKING_NODES_SOURCE,
            "comps.py": WORKING_PROJECT_SOURCE,
        }
    )
    tatolabd = start_tatolabd()
    project_id = tatolabd.run_project(
        TatolabRunOfAProject(working_directory=project_directory)
    ).await_loaded()["project_id"]
    tatolabd.await_stderr_containing(ENGINE_STARTED_LOG_LINE)
    local_api = tatolabd.local_api_client()
    deadline = time.monotonic() + WORK_SEEN_AND_GONE_TIMEOUT_SECONDS

    def the_components_once(carry: "Callable[[dict[str, Any]], bool]") -> "dict[str, Any]":
        while True:
            (working_node,) = [
                node
                for node in local_api.graph(project_id)["nodes"]
                if node["name"] == "works-in-the-background"
            ]
            components = working_node["components"]
            if carry(components):
                return components
            assert time.monotonic() < deadline, f"the graph never came to carry it: {components}"
            time.sleep(0.1)

    working = the_components_once(lambda components: len(components.get("background_work", [])) == 3)
    assert working["background_work"] == [
        {"name": "Converting sky.exr", "state": "under_way", "share_done": 0.25},
        {"name": "Reading sky.exr", "state": "done"},
        {"name": "Fetching stars.exr", "state": "failed", "failed_because": "the server is gone"},
    ]
    assert working["state"] == "Running", working
    assert working["not_ready_because"] is None, working
    assert working["health"] == "healthy", working

    (project_directory / "die").touch()
    restarted = the_components_once(
        lambda components: components["state"] == "Running"
        and components["helper_process_restarts"]["restart_count"] == 1
    )
    assert "background_work" not in restarted, restarted
