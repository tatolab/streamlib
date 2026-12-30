# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A performance recording of a project whose nodes run in processes of their own.

Each node's runs reach the recording's file from the process that ran them, up to where one is
killed. Asserted from outside, off what `stop_recording` answers and the file it saved.
"""

from __future__ import annotations

import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from performance_recording_file import runs_on_each_track
from platform_the_suite_runs_on import kill_process_at_once
from project_runs_on_tatolabd import TatolabRunOfAProject
from runtime_process_under_test import ENGINE_STARTED_LOG_LINE

pytestmark = pytest.mark.requires_gpu

#: Enough that the recording writes its file several times over.
RUNS_WAITED_FOR = 60

LONGEST_WAIT_FOR_RUNS_SECONDS = 30.0

#: Written into `nodes/ticking.py`, given the directory the nodes write their process ids in.
TICKING_NODES_SOURCE = '''\
"""Two nodes on the project's beat, each writing its process id and a byte for each run where a
test reads them."""

from typing import Callable
import os
from pathlib import Path

from tatolab.sdk import OutputPin, RuntimeContextLimitedAccess, Trigger, node


def _noting_each_run_of(name: str) -> Callable[[RuntimeContextLimitedAccess], None]:
    Path({noted_directory!r}, name + ".process-id").write_text(str(os.getpid()))
    runs = Path({noted_directory!r}, name + ".runs").open("ab", buffering=0)

    def note_a_run(ctx: RuntimeContextLimitedAccess) -> None:
        runs.write(b".")

    return note_a_run


@node(execution="continuous")
def KilledWhileRecorded(
    *, nothing_to_downstream: OutputPin[Trigger]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Notes each run."""
    return _noting_each_run_of("killed-while-recorded")


@node(execution="continuous")
def RunsThroughout(
    *, nothing_to_downstream: OutputPin[Trigger]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Notes each run."""
    return _noting_each_run_of("runs-throughout")
'''

TICKING_PROJECT_SOURCE = '''\
from tatolab.sdk import CompBuilder, graph_generator

from nodes.ticking import KilledWhileRecorded, RunsThroughout


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    comp_builder.add(KilledWhileRecorded, name="killed-while-recorded")
    comp_builder.add(RunsThroughout, name="runs-throughout")
'''


def test_a_recording_holds_each_nodes_runs_and_those_of_one_killed_partway(
    make_tatolab_project: "Callable[..., Any]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
    tmp_path: Path,
):
    """Both nodes have a track with a slice for each run in its tick, and the runs of the node whose process
    is killed partway through are in the file, which is whole.

    Fail-without-fix: only nodes in the runtime's own process are recorded, so neither has a track.
    """
    noted = tmp_path / "noted"
    noted.mkdir()
    project_directory = make_tatolab_project(
        {
            "nodes/__init__.py": "",
            "nodes/ticking.py": TICKING_NODES_SOURCE.format(noted_directory=str(noted)),
            "comps.py": TICKING_PROJECT_SOURCE,
        }
    )
    tatolabd = start_tatolabd()
    project_id = tatolabd.run_project(
        TatolabRunOfAProject(working_directory=project_directory)
    ).await_loaded()["project_id"]
    tatolabd.await_stderr_containing(ENGINE_STARTED_LOG_LINE)
    local_api = tatolabd.local_api_client()
    local_api.await_every_node_running(project=project_id)

    def runs_noted_by(node: str) -> int:
        return (noted / f"{node}.runs").stat().st_size

    def await_more_runs_of(node: str) -> int:
        """Wait until `node` ran `RUNS_WAITED_FOR` times more; answers how many more it ran."""
        runs_before = runs_noted_by(node)
        deadline = time.monotonic() + LONGEST_WAIT_FOR_RUNS_SECONDS
        while (more := runs_noted_by(node) - runs_before) < RUNS_WAITED_FOR:
            assert time.monotonic() < deadline, f"{node} ran {more} times"
            time.sleep(0.05)
        return more

    started = local_api.call_tool("start_recording", {"project_id": project_id, "seconds": 60})
    ran_before_the_kill = await_more_runs_of("killed-while-recorded")
    kill_process_at_once(int((noted / "killed-while-recorded.process-id").read_text()))
    ran_after_the_kill = await_more_runs_of("runs-throughout")
    saved = local_api.call_tool("stop_recording", {"recording_id": started["recording_id"]})

    runs_of = runs_on_each_track(Path(saved["path"]).read_bytes()).runs_on_a_tick
    killed_partway = runs_of["main-killed-while-recorded"]
    # One run may have been under way as the recording began, and one as it ended.
    assert killed_partway >= ran_before_the_kill - 1, runs_of
    assert runs_of["main-runs-throughout"] >= ran_after_the_kill - 1, runs_of
    assert saved["events_lost"] == 0, saved
