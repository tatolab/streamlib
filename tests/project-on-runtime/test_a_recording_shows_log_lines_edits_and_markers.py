# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a recording says of the moments something else happened: a line logged, an edit, a marker.

Asserted from outside, off the runtime's own answers about the recording it saved.
"""

from __future__ import annotations

import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import write_a_hand_written_graph_project
from runtime_process_under_test import ENGINE_STARTED_LOG_LINE

pytestmark = pytest.mark.requires_gpu

LEVEL_SET_WHILE_RECORDING = 0.75

LOGGING_NODE_SOURCE = '''\
"""A node that logs the level each run reads."""

import time
from typing import Callable

from tatolab.sdk import Input, RuntimeContextLimitedAccess, log, node


@node(execution="continuous")
def SaysItsLevel(*, level: Input[float] = Input(0.25)) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Logs its level in the middle of each run."""

    def on_the_beat(ctx: RuntimeContextLimitedAccess) -> None:
        time.sleep(0.002)
        log.warning("the level is read", level=level.get())
        time.sleep(0.002)

    return on_the_beat
'''

#: The node, its `level` saved at 0.25, as the project `main`'s one node.
GRAPH_HOLDING_THE_LOGGING_NODE = {
    "comp": "main",
    "nodes": [
        {
            "name": "says",
            "type": "logging_node:SaysItsLevel",
            "input_values": {"level": 0.25},
        }
    ],
    "links": [],
}


def test_a_line_an_edit_and_a_marker_are_where_they_happened(
    tmp_path: Path,
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    """Fail-without-fix: what a node said as it ran, and what was changed then, is in other files."""
    project = write_a_hand_written_graph_project(
        tmp_path / "project", GRAPH_HOLDING_THE_LOGGING_NODE
    )
    (tmp_path / "project" / "logging_node.py").write_text(LOGGING_NODE_SOURCE)
    tatolabd = start_tatolabd()
    project_id = tatolabd.run_project(project.tatolab_run).await_loaded()["project_id"]
    tatolabd.await_stderr_containing(ENGINE_STARTED_LOG_LINE)
    local_api = tatolabd.local_api_client()
    [says] = local_api.await_every_node_running(project=project_id)["nodes"]
    started = local_api.call_tool("start_recording", {"project_id": project_id, "seconds": 30})
    recording = {"recording_id": started["recording_id"]}
    time.sleep(0.5)
    local_api.call_tool(
        "transact",
        {
            "operations": [
                {
                    "operation": "set_node_input_value",
                    "comp": local_api.the_comp_placed_alone(project_id),
                    "node": says["id"],
                    "input": "level",
                    "value": LEVEL_SET_WHILE_RECORDING,
                }
            ]
        },
    )
    time.sleep(0.5)
    marked = local_api.call_tool("add_recording_marker", {**recording, "name": "it looked wrong"})
    time.sleep(0.2)
    saved = local_api.call_tool("stop_recording", recording)
    assert saved["events_lost"] == 0, saved

    def ask(sql: str) -> "list[list[Any]]":
        return local_api.call_tool(
            "query_recording", {**recording, "sql": sql, "at_most": 100}
        )["rows"]

    [[runs]] = ask("select count(*) from slice where name = 'main-says'")
    [[lines, inside_a_run]] = ask(
        "select count(*), sum(exists (select 1 from slice run where run.track_id = node.id "
        "and line.ts between run.ts + 2000000 and run.ts + run.dur - 2000000)) "
        "from slice line join track on line.track_id = track.id "
        "join track node on track.parent_id = node.id "
        "where track.name = 'log lines' and node.name = 'main-says' "
        "and line.name = 'the level is read'"
    )
    assert runs > 20
    assert abs(lines - runs) <= 1, (lines, runs)
    assert lines - inside_a_run <= 1, "each line is in the middle of the run that logged it"

    [[edit_words, edited_at_ns]] = ask(
        "select slice.name, ts - trace_start() from slice join track on track_id = track.id "
        "where track.name = 'edits'"
    )
    assert "level" in edit_words
    [[marker_name, marked_at_ns]] = ask(
        "select slice.name, ts - trace_start() from slice join track on track_id = track.id "
        "where track.name = 'markers'"
    )
    assert marker_name == "it looked wrong"
    assert abs(marked_at_ns - marked["after_ns"]) < 1_000_000
    assert 400_000_000 < edited_at_ns < marked_at_ns - 400_000_000

    listed = local_api.call_tool("list_recorded_runs", {**recording, "at_most": 100})["runs"]
    assert {run["node"] for run in listed} == {"main-says"}
