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
from performance_recording_file import runs_on_a_tick_on_each_track
from platform_the_suite_runs_on import kill_process_at_once
from project_runs_on_tatolabd import TatolabRunOfAProject
from runtime_process_under_test import ENGINE_STARTED_LOG_LINE

pytestmark = pytest.mark.requires_gpu

#: Long enough that the recording writes its file several times over.
RECORDED_FOR_SECONDS = 1.0

#: The beat a project naming none runs on.
TICKS_A_SECOND = 60

#: Written into `nodes/ticking.py`, given the directory the nodes write their process ids in.
TICKING_NODES_SOURCE = '''\
"""Two nodes on the project's beat, each writing its process id where a test reads it."""

from typing import Callable
import os
from pathlib import Path

from tatolab.sdk import OutputPin, RuntimeContextLimitedAccess, Trigger, node


def _note_the_process_id_of(name: str) -> None:
    Path({process_ids_directory!r}, name).write_text(str(os.getpid()))


@node(execution="continuous")
def KilledWhileRecorded(
    *, nothing_to_downstream: OutputPin[Trigger]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Does nothing each tick."""
    _note_the_process_id_of("killed-while-recorded")
    return lambda ctx: None


@node(execution="continuous")
def RunsThroughout(
    *, nothing_to_downstream: OutputPin[Trigger]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Does nothing each tick."""
    _note_the_process_id_of("runs-throughout")
    return lambda ctx: None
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
    process_ids = tmp_path / "process-ids"
    process_ids.mkdir()
    project_directory = make_tatolab_project(
        {
            "nodes/__init__.py": "",
            "nodes/ticking.py": TICKING_NODES_SOURCE.format(
                process_ids_directory=str(process_ids)
            ),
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

    started = local_api.call_tool("start_recording", {"project_id": project_id, "seconds": 60})
    time.sleep(RECORDED_FOR_SECONDS)
    kill_process_at_once(int((process_ids / "killed-while-recorded").read_text()))
    time.sleep(RECORDED_FOR_SECONDS)
    saved = local_api.call_tool("stop_recording", {"recording_id": started["recording_id"]})

    runs_of = runs_on_a_tick_on_each_track(Path(saved["path"]).read_bytes())
    killed_partway = runs_of["main-killed-while-recorded"]
    assert killed_partway > TICKS_A_SECOND * RECORDED_FOR_SECONDS / 2, runs_of
    assert runs_of["main-runs-throughout"] > killed_partway, runs_of
    assert saved["events_lost"] == 0, saved
