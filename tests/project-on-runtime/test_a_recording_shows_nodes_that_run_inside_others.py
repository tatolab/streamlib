# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a recording says of nodes that run inside another's run: function nodes and joined shaders.

Asserted from outside, off the runtime's own answers about the recording it saved.
"""

from __future__ import annotations

import time
from collections.abc import Callable
from typing import Any

import pytest

import shader_node_projects
from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import TatolabRunOfAProject
from runtime_process_under_test import ENGINE_STARTED_LOG_LINE

pytestmark = pytest.mark.requires_gpu

SECONDS_RECORDED = 1.0

#: How long one call of the function node sleeps.
NANOSECONDS_OF_A_SLOW_CALL = 4_000_000

NODES_SOURCE = '''\
"""A slow function node, and a node that reads it."""

import time
from typing import Callable

from tatolab.sdk import Input, RuntimeContextLimitedAccess, node


def _take_a_while() -> None:
    time.sleep(0.004)


@node
def TakesAWhile(level: float = 0.5) -> float:
    """Gives `level` after a while."""
    _take_a_while()
    return level


@node(execution="continuous")
def ReadsALevel(*, level: Input[float] = Input(0.25)) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads its level once each run."""

    def on_the_beat(ctx: RuntimeContextLimitedAccess) -> None:
        level.get()

    return on_the_beat
'''

COMPS_SOURCE = '''\
from tatolab.sdk import CompBuilder, FloatToInteger, graph_generator

from nodes.levels import ReadsALevel, TakesAWhile


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    first = comp_builder.add(TakesAWhile, name="first")
    reader = comp_builder.add(ReadsALevel, name="reader")
    comp_builder.connect(first.output("result"), reader.input("level"))
    pooled = comp_builder.add(TakesAWhile, name="pooled")
    converter = comp_builder.add(FloatToInteger, name="converter")
    comp_builder.connect(pooled.output("result"), converter.input("value"))
'''


def ask_the_recording_made_of(
    tatolabd: TatolabdUnderTest, project_id: str
) -> "Callable[[str], list[list[Any]]]":
    """Record the project for `SECONDS_RECORDED`; answers what asks the recording."""
    local_api = tatolabd.local_api_client()
    started = local_api.call_tool("start_recording", {"project_id": project_id, "seconds": 30})
    recording = {"recording_id": started["recording_id"]}
    time.sleep(SECONDS_RECORDED)
    saved = local_api.call_tool("stop_recording", recording)
    assert saved["events_lost"] == 0, saved

    def ask(sql: str) -> "list[list[Any]]":
        return local_api.call_tool(
            "query_recording", {**recording, "sql": sql, "at_most": 100}
        )["rows"]

    return ask


def test_a_function_nodes_calls_are_inside_the_run_of_the_node_that_reads_it(
    make_tatolab_project: "Callable[..., Any]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    """Fail-without-fix: a reader's run is long, and nothing says a function node made it so."""
    project_directory = make_tatolab_project(
        {"nodes/__init__.py": "", "nodes/levels.py": NODES_SOURCE, "comps.py": COMPS_SOURCE}
    )
    tatolabd = start_tatolabd()
    project_id = tatolabd.run_project(
        TatolabRunOfAProject(working_directory=project_directory)
    ).await_loaded()["project_id"]
    tatolabd.await_stderr_containing(ENGINE_STARTED_LOG_LINE)
    local_api = tatolabd.local_api_client()
    nodes = local_api.await_every_node_running(project=project_id)["nodes"]
    [first] = [node for node in nodes if node["name"].endswith("first")]
    local_api.call_tool(
        "transact",
        {
            "operations": [
                {
                    "operation": "rename_node",
                    "comp": local_api.the_comp_placed_alone(project_id),
                    "node": first["id"],
                    "name": "slow",
                }
            ]
        },
    )
    ask = ask_the_recording_made_of(tatolabd, project_id)

    calls_in_a_run_of = {
        (call, run): (calls, shortest_ns)
        for call, run, calls, shortest_ns in ask(
            "select call.name, run.name, count(*), min(call.dur) from slice call "
            "join track blocks on call.track_id = blocks.id "
            "join track node on blocks.parent_id = node.id "
            "join slice run on run.track_id = node.id "
            "and call.ts >= run.ts and call.ts + call.dur <= run.ts + run.dur "
            "where blocks.name = 'blocks' and call.name glob 'main-*' group by 1, 2"
        )
    }
    assert set(calls_in_a_run_of) >= {("main-slow", "main-reader")}, calls_in_a_run_of
    [[runs]] = ask("select count(*) from slice where name = 'main-reader'")
    calls, shortest_ns = calls_in_a_run_of[("main-slow", "main-reader")]
    assert runs > 20
    assert abs(calls - runs) <= 1, (calls, runs)
    assert shortest_ns >= NANOSECONDS_OF_A_SLOW_CALL
    [the_pools_calls] = [
        calls for (call, _), (calls, _) in calls_in_a_run_of.items() if call == "main-pooled"
    ]
    assert the_pools_calls > 20

    tracks = {name for [name] in ask("select distinct name from track")}
    assert not tracks & {"main-slow", "main-first", "main-pooled"}, "their time is counted once"


def test_shader_nodes_joined_into_one_have_one_row_named_for_all_of_them(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    """Fail-without-fix: the last shader's row holds the work of all of them, and does not say so."""
    tatolabd = start_tatolabd_running_project(
        shader_node_projects.tint_into_invert_fused_publishing_until_stopped
    )
    project_id = tatolabd.await_the_latest_project_loaded()
    tatolabd.await_marker("PROBE_RESULT")
    ask = ask_the_recording_made_of(tatolabd, project_id)

    runs_of_each_row = dict(
        ask(
            "select track.name, count(*) from slice join track on track_id = track.id "
            "where slice.name = track.name group by 1"
        )
    )
    comp = shader_node_projects.tint_into_invert_fused_publishing_until_stopped.__name__
    joined = f"{comp}-tint + {comp}-invert"
    assert set(runs_of_each_row) == {f"{comp}-source", joined, f"{comp}-sink"}
    assert runs_of_each_row[joined] > 20, runs_of_each_row
