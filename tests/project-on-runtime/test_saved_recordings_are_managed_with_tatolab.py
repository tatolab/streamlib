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

    assert exported not in listed()
    recordings("import", str(copy), "--name", "From elsewhere")
    imported = next(one for one in listed().values() if one["name"] == "From elsewhere")
    assert imported["project_name"] == listed()[kept]["project_name"], imported
    compared = recordings("compare", kept, imported["recording_id"])
    print(compared)
    row_of_the_node = next(line for line in compared.splitlines() if "main-ticking" in line)
    assert row_of_the_node.count(" ms") == 6, compared
    recordings("delete", imported["recording_id"])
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


STEPPING_NODE_SOURCE = '''\
import time
from typing import Callable

from tatolab.sdk import Input, RuntimeContextLimitedAccess, node, performance


@node(execution="continuous")
def Stepping(
    *, step_seconds: Input[float] = Input(0.001), polishes: Input[bool] = Input(False)
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Takes a step as long as it is told, and another when it polishes."""

    def step(ctx: RuntimeContextLimitedAccess) -> None:
        with performance.timed_block("sort"):
            time.sleep(step_seconds.get())
        if polishes.get():
            with performance.timed_block("polish"):
                pass

    return step
'''

STEPPING_PROJECT_SOURCE = '''\
from tatolab.sdk import CompBuilder, graph_generator

from nodes.stepping import Stepping


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    comp_builder.add(Stepping, name="stepping")
'''


def test_two_recordings_are_compared_with_the_inputs_that_differed(
    make_tatolab_project: "Callable[..., Any]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
    run_tatolab: "Callable[..., Any]",
):
    project_directory = make_tatolab_project(
        {
            "nodes/__init__.py": "",
            "nodes/stepping.py": STEPPING_NODE_SOURCE,
            "comps.py": STEPPING_PROJECT_SOURCE,
        }
    )
    tatolabd = start_tatolabd()
    project_id = tatolabd.run_project(
        TatolabRunOfAProject(working_directory=project_directory)
    ).await_loaded()["project_id"]
    local_api = tatolabd.local_api_client()
    [stepping] = local_api.await_every_node_running(project=project_id)["nodes"]

    def record() -> str:
        started = local_api.call_tool("start_recording", {"project_id": project_id})
        time.sleep(RECORDED_FOR_SECONDS)
        local_api.call_tool("stop_recording", {"recording_id": started["recording_id"]})
        return started["recording_id"]

    def compare(recording_a: str, recording_b: str) -> "dict[str, Any]":
        return local_api.call_tool(
            "compare_recordings",
            {"recording_id_a": recording_a, "recording_id_b": recording_b},
        )

    before = record()
    for changed_input, value in (("step_seconds", 0.004), ("polishes", True)):
        local_api.call_tool(
            "set_node_input_value",
            {
                "comp": local_api.the_comp_placed_alone(project_id),
                "node": stepping["id"],
                "input": changed_input,
                "value": value,
                "mode": "live",
            },
        )
    after = record()

    with_itself = compare(before, before)
    assert with_itself["pictures"]["per_second_difference"] == 0, with_itself
    assert len(with_itself["times"]) >= 2, with_itself
    for row in with_itself["times"]:
        assert row["a"] == row["b"], row
        assert row["median_lasted_ns_difference"] == 0, row
        assert row["ninety_ninth_lasted_ns_difference"] == 0, row
    assert with_itself["input_values"]["that_differ"] == []

    compared = compare(before, after)
    print(compared)
    rows = {row["name"]: row for row in compared["times"]}
    node_name = compared["pictures"]["a"]["node"]
    assert rows["sort"]["median_lasted_ns_difference"] > 2_000_000, rows["sort"]
    assert compared["times"][rows["sort"]["inside_of"]] == rows[node_name]
    assert "a" not in rows["polish"] and rows["polish"]["b"]["block_count"] > 0, rows["polish"]
    differ = {
        differs["input"]: (differs["a"], differs["b"])
        for differs in compared["input_values"]["that_differ"]
    }
    assert differ == {"step_seconds": ("0.001", "0.004"), "polishes": ("false", "true")}

    printed = run_tatolab(
        "recordings", "compare", before, after, working_directory=project_directory
    )
    assert printed.returncode == 0, printed.stderr
    print(printed.stdout)
    assert "step_seconds  0.001  0.004" in printed.stdout
    assert "Pictures a second" in printed.stdout and "  polish" in printed.stdout
