# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The performance recordings a runtime saved, managed from outside with `tatolab recordings`."""

from __future__ import annotations

import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from performance_recording_file import runs_on_each_track
from project_runs_on_tatolabd import TatolabRunOfAProject

pytestmark = pytest.mark.requires_gpu

RECORDED_FOR_SECONDS = 0.5

TICKING_NODE_SOURCE = '''\
from typing import Callable

from tatolab.sdk import OutputPin, RuntimeContextLimitedAccess, Trigger, node


@node(execution="continuous")
def Ticking(
    *, nothing_to_downstream: OutputPin[Trigger]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Does nothing each tick."""
    return lambda ctx: None
'''

TICKING_PROJECT_SOURCE = '''\
from tatolab.sdk import CompBuilder, graph_generator

from nodes.ticking import Ticking


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    comp_builder.add(Ticking, name="ticking")
'''


def test_recordings_are_listed_renamed_kept_exported_deleted_and_held_to_their_limits(
    make_tatolab_project: "Callable[..., Any]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
    run_tatolab: "Callable[..., Any]",
    tmp_path: Path,
):
    project_directory = make_tatolab_project(
        {
            "nodes/__init__.py": "",
            "nodes/ticking.py": TICKING_NODE_SOURCE,
            "comps.py": TICKING_PROJECT_SOURCE,
        }
    )
    tatolabd = start_tatolabd()
    project_id = tatolabd.run_project(
        TatolabRunOfAProject(working_directory=project_directory)
    ).await_loaded()["project_id"]
    local_api = tatolabd.local_api_client()
    local_api.await_every_node_running(project=project_id)

    def recordings(*arguments: str) -> str:
        ended = run_tatolab("recordings", *arguments, working_directory=project_directory)
        assert ended.returncode == 0, ended.stderr
        return ended.stdout

    def record() -> "dict[str, Any]":
        started = local_api.call_tool("start_recording", {"project_id": project_id})
        time.sleep(RECORDED_FOR_SECONDS)
        return local_api.call_tool("stop_recording", {"recording_id": started["recording_id"]})

    def listed() -> "dict[str, dict[str, Any]]":
        answer = local_api.call_tool("list_recordings", {})
        return {recording["recording_id"]: recording for recording in answer["recordings"]}

    kept, exported, oldest_not_kept = (record()["recording_id"] for _ in range(3))
    recordings("rename", kept, "Before the change")
    recordings("keep", kept)
    table = recordings()
    print(table)
    row_of_the_kept = next(line for line in table.splitlines() if kept in line)
    assert row_of_the_kept.startswith("Before the change"), table
    assert listed()[kept]["project_name"] in row_of_the_kept, table
    assert " kept " in row_of_the_kept and " s " in row_of_the_kept, table
    assert exported in table and oldest_not_kept in table

    slowest = recordings("slowest", kept, "--at-most", "1")
    print(slowest)
    assert "main-ticking" in slowest and " ms " in slowest and "There are more" in slowest, slowest
    runs_in_the_file = runs_on_each_track(Path(listed()[kept]["path"]).read_bytes()).all_runs
    totals = recordings("totals", kept)
    print(totals)
    row_of_the_node = next(line for line in totals.splitlines() if "main-ticking" in line)
    assert int(row_of_the_node.split()[1]) == runs_in_the_file["main-ticking"], totals
    count = "SELECT count(*) AS runs FROM slice WHERE name = 'main-ticking'"
    answered = local_api.call_tool("query_recording", {"recording_id": kept, "sql": count})
    assert answered["rows"] == [[runs_in_the_file["main-ticking"]]], answered
    changes_it = run_tatolab(
        "recordings", "query", kept, "DELETE FROM slice", working_directory=project_directory
    )
    assert changes_it.returncode != 0 and "the query is not run" in changes_it.stderr, changes_it

    copy = tmp_path / "exported.pftrace"
    assert "names" in recordings("export", exported, str(copy))
    assert runs_on_each_track(copy.read_bytes()).runs_on_a_tick["main-ticking"] > 0
    recordings("delete", exported)
    assert set(listed()) == {kept, oldest_not_kept}

    room_for_two = sum(recording["bytes"] for recording in listed().values()) * 1.2
    recordings("limits", "--most-gigabytes", f"{room_for_two / 1e9:.9f}")
    newest = record()["recording_id"]
    assert set(listed()) == {kept, newest}, "the oldest not kept makes room, and no kept one does"

    recordings("limits", "--longest-seconds", "1")
    ending_by_itself = local_api.call_tool("start_recording", {"project_id": project_id})
    deadline = time.monotonic() + 15
    while (ended := listed()[ending_by_itself["recording_id"]].get("ended")) is None:
        assert time.monotonic() < deadline, "it records on past its time limit"
        time.sleep(0.1)
    assert ended["recorded_for_ms"] == pytest.approx(1000, abs=500), ended
    assert ended["events"]["lost"] == 0 and ended["events"]["recorded"] > 0, ended
