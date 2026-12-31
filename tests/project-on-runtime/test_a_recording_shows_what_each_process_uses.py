# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What each node's process holds in memory and writes to disk, in a recording.

Asserted from outside, off the runtime's own answers about the recording it saved.
"""

from __future__ import annotations

import sys
import time
from collections.abc import Callable
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import TatolabRunOfAProject
from runtime_process_under_test import ENGINE_STARTED_LOG_LINE

pytestmark = pytest.mark.requires_gpu

SECONDS_RECORDED = 3.0

#: The program one node hands its frames to, as one hands them to an encoder.
PROGRAM_WRITING_WHAT_IT_READS = '''\
import sys

with open(sys.argv[1], "wb", buffering=0) as written:
    while frame := sys.stdin.buffer.read(1_000_000):
        written.write(frame)
'''

NODES_SOURCE = '''\
"""A node that keeps every picture, one that writes them, and one whose program does."""

import subprocess
import sys
from pathlib import Path
from typing import Callable

from tatolab.sdk import RuntimeContextLimitedAccess, node

HERE = Path(__file__).parent.parent
A_PICTURE = bytes(range(250)) * 4_000


@node(execution="continuous")
def Keeps() -> Callable[[RuntimeContextLimitedAccess], None]:
    """Keeps a megabyte each run."""
    kept: list[bytearray] = []
    return lambda ctx: kept.append(bytearray(A_PICTURE))


@node(execution="continuous")
def Writes() -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes a megabyte to a file each run."""
    written = open(HERE / "by_itself", "wb", buffering=0)
    return lambda ctx: (written.write(A_PICTURE), None)[1]


@node(execution="continuous")
def HandsOn() -> Callable[[RuntimeContextLimitedAccess], None]:
    """Hands a megabyte each run to a program that writes it to a file."""
    program = subprocess.Popen(
        [sys.executable, HERE / "program.py", HERE / "by_its_program"],
        stdin=subprocess.PIPE,
        bufsize=0,
    )

    def on_the_beat(ctx: RuntimeContextLimitedAccess) -> None:
        assert program.stdin is not None
        program.stdin.write(A_PICTURE)

    return on_the_beat
'''

PROJECT_SOURCE = '''\
from tatolab.sdk import CompBuilder, graph_generator

from nodes.pictures import HandsOn, Keeps, Writes


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    comp_builder.add(Keeps, name="keeps")
    comp_builder.add(Writes, name="writes")
    comp_builder.add(HandsOn, name="hands_on")
'''

#: Each figure of each process, in the order it was so.
FIGURES = """
select process.name, figure.name, counter.ts, counter.value
from counter join track figure on counter.track_id = figure.id
join track process on figure.parent_id = process.id
join track processes on process.parent_id = processes.id
where processes.name = 'memory and disk' order by counter.ts
"""


@pytest.mark.skipif(
    sys.platform == "win32", reason="asserts the names of the figures of Linux and macOS"
)
def test_a_node_that_keeps_every_picture_climbs_and_one_that_writes_them_shows_how_fast(
    make_tatolab_project: "Callable[..., Any]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    """Fail-without-fix: a recording says nothing of what a node's process uses."""
    project_directory = make_tatolab_project(
        {
            "nodes/__init__.py": "",
            "nodes/pictures.py": NODES_SOURCE,
            "program.py": PROGRAM_WRITING_WHAT_IT_READS,
            "comps.py": PROJECT_SOURCE,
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
    local_api.call_tool("stop_recording", {"recording_id": started["recording_id"]})

    figures: "dict[tuple[str, str], list[tuple[int, float]]]" = {}
    for process, figure, at_ns, value in local_api.call_tool(
        "query_recording",
        {"recording_id": started["recording_id"], "sql": FIGURES, "at_most": 1000},
    )["rows"]:
        figures.setdefault((process, figure), []).append((at_ns, value))
    assert {process for process, _ in figures} == {
        "runtime, every project",
        "main-keeps",
        "main-writes",
        "main-hands_on",
    }

    def runs_a_second(node: str) -> float:
        [[runs]] = local_api.call_tool(
            "query_recording",
            {
                "recording_id": started["recording_id"],
                "sql": f"select count(*) from slice where name = '{node}'",
                "at_most": 1,
            },
        )["rows"]
        return runs / SECONDS_RECORDED

    kept = [value for _, value in figures["main-keeps", "memory, GB"]]
    assert len(kept) > 5, figures
    assert kept == sorted(kept), "it lets go of nothing"
    grew_by = (kept[-1] - kept[0]) * 1000
    assert grew_by == pytest.approx(runs_a_second("main-keeps") * SECONDS_RECORDED, rel=0.3)

    for node in ("main-writes", "main-hands_on"):
        written = [value for _, value in figures[node, "written to disk, MB/s"]]
        # Each run writes a megabyte.
        assert sum(written) / len(written) == pytest.approx(runs_a_second(node), rel=0.3), (
            node,
            written,
        )
    assert max(value for _, value in figures["main-keeps", "written to disk, MB/s"]) < 1
