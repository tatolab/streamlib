# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A custom Python node that times blocks of its own code and reports a value, in a recording.

Asserted from outside, off the runtime's own answers about the recording it saved.
"""

from __future__ import annotations

import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import TatolabRunOfAProject
from runtime_process_under_test import ENGINE_STARTED_LOG_LINE

pytestmark = pytest.mark.requires_gpu

SECONDS_RECORDED = 1.5

FINDING_NODE_SOURCE = '''\
"""A node that finds people, as its author would write it, and one that never stops marking."""

import gc
from typing import Callable

from tatolab.sdk import OutputPin, RuntimeContextLimitedAccess, Trigger, node, performance


@performance.timed_block("run the model")
def run_the_model() -> int:
    return 3


@node(execution="continuous")
def FindPeople(
    *, nothing_to_downstream: OutputPin[Trigger]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Finds people."""

    def find(ctx: RuntimeContextLimitedAccess) -> None:
        with performance.timed_block("find people"):
            performance.report_value("people", run_the_model() + 0.5)
        try:
            with performance.timed_block("read the badge"):
                raise ValueError("no badge")
        except ValueError:
            pass
        for name in (None, 7, "", "\\ud800", "nul\\0", "long" * 1000):
            with performance.timed_block(name):
                performance.report_value(name, 1)
        gc.collect()

    return find


@node(execution="continuous")
def MarksWithoutEnd(
    *, nothing_to_downstream: OutputPin[Trigger]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Marks more in each run than its board holds."""

    def mark(ctx: RuntimeContextLimitedAccess) -> None:
        for _ in range(20_000):
            with performance.timed_block("step"):
                pass

    return mark
'''

FINDING_PROJECT_SOURCE = '''\
from tatolab.sdk import CompBuilder, graph_generator

from nodes.finding import {node}


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    comp_builder.add({node}, name="marking")
'''


@pytest.fixture
def record_a_project_of(
    make_tatolab_project: "Callable[..., Any]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
) -> "Callable[[str], tuple[dict[str, Any], Callable[[str], list[list[Any]]]]]":
    """Records a project of one node; answers what stopping said and what asks the recording."""

    def record(node: str) -> "tuple[dict[str, Any], Callable[[str], list[list[Any]]]]":
        project_directory = make_tatolab_project(
            {
                "nodes/__init__.py": "",
                "nodes/finding.py": FINDING_NODE_SOURCE,
                "comps.py": FINDING_PROJECT_SOURCE.format(node=node),
            }
        )
        tatolabd = start_tatolabd()
        project_id = tatolabd.run_project(
            TatolabRunOfAProject(working_directory=project_directory)
        ).await_loaded()["project_id"]
        tatolabd.await_stderr_containing(ENGINE_STARTED_LOG_LINE)
        local_api = tatolabd.local_api_client()
        local_api.await_every_node_running(project=project_id)
        started = local_api.call_tool("start_recording", {"project_id": project_id, "seconds": 30})
        time.sleep(SECONDS_RECORDED)
        saved = local_api.call_tool("stop_recording", {"recording_id": started["recording_id"]})

        def ask(sql: str) -> "list[list[Any]]":
            answered = local_api.call_tool(
                "query_recording",
                {"recording_id": started["recording_id"], "sql": sql, "at_most": 100},
            )
            return answered["rows"]

        return saved, ask

    return record


def test_a_nodes_blocks_nest_under_it_its_value_is_a_line_and_no_name_fails_it(
    record_a_project_of: "Callable[[str], Any]",
):
    """Fail-without-fix: a recording holds nothing of what a node's own code did."""
    saved, ask = record_a_project_of("FindPeople")
    assert saved["events_lost"] == 0, saved

    runs = ask("select count(*) from slice where name = 'main-marking'")[0][0]
    assert runs > 10, "the node kept running whatever it named its blocks"
    [[nested]] = ask(
        "select count(*) from slice inner_block "
        "join slice outer_block on inner_block.parent_id = outer_block.id "
        "join track blocks on outer_block.track_id = blocks.id "
        "join track node on blocks.parent_id = node.id "
        "where inner_block.name = 'run the model' and outer_block.name = 'find people' "
        "and blocks.name = 'blocks' and node.name = 'main-marking' "
        "and extract_arg(inner_block.arg_set_id, 'debug.tick') is not null"
    )
    assert abs(nested - runs) <= 1
    [[inside_a_run]] = ask(
        "select count(*) from slice block join slice run "
        "on run.name = 'main-marking' and block.ts >= run.ts "
        "and block.ts + block.dur <= run.ts + run.dur where block.name = 'find people'"
    )
    assert abs(inside_a_run - runs) <= 1
    assert ask(
        "select distinct extract_arg(arg_set_id, 'debug.raised') from slice "
        "where name = 'read the badge'"
    ) == [[1]]
    assert ask(
        "select distinct counter.value from counter join track on counter.track_id = track.id "
        "where track.name = 'people'"
    ) == [[3.5]]
    names = {name for [name] in ask("select distinct name from slice")}
    assert {"unnamed", "nul", "long" * 16} <= names, names
    assert any(name.startswith("garbage collection of generation") for name in names), names


def test_a_node_marking_in_a_tight_loop_keeps_running_and_what_is_lost_is_counted(
    record_a_project_of: "Callable[[str], Any]",
):
    saved, ask = record_a_project_of("MarksWithoutEnd")
    [[runs, longest_ns]] = ask("select count(*), max(dur) from slice where name = 'main-marking'")
    [[blocks]] = ask("select count(*) from slice where name = 'step'")
    assert saved["events_lost"] > 0, saved
    assert blocks > 0
    assert blocks + saved["events_lost"] >= 20_000 * (runs - 1), "each is there or counted lost"
    assert longest_ns / 20_000 < 100_000, f"a block took {longest_ns / 20_000} ns"
