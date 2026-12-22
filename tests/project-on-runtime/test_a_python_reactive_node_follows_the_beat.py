# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A reactive node in a helper process, fed by two continuous nodes on the project's beat, runs
once for each tick as that tick: it reads the tick on `ctx.tick`, and on each port what its
upstream wrote on that tick or an earlier one, never once for each input that arrives."""

from __future__ import annotations

from pathlib import Path

import pytest

from helper_placement_observation import StartTatolabdRunningProject
from project_runs_on_tatolabd import write_a_hand_written_graph_project
from runtime_process_under_test import NOT_A_MARKER_LINE, MarkerLineParser

#: The runs of the follower the test reads once it follows the beat.
RUNS_READ = 60

GRAPH_OF_A_FOLLOWER_OF_TWO_NODES_ON_THE_BEAT = {
    "comp": "main",
    "nodes": [
        {"name": "quicker", "type": "beat_follower_probe_nodes:WritesItsTickOnTheBeat"},
        {"name": "slower", "type": "beat_follower_probe_nodes:WritesItsTickOnTheBeatAfterAPause"},
        {"name": "follower", "type": "beat_follower_probe_nodes:ReportsTheTickOfEachRun"},
    ],
    "links": [
        {
            "source": {"node": "quicker", "port": "ticks"},
            "target": {"node": "follower", "port": "quicker"},
        },
        {
            "source": {"node": "slower", "port": "ticks"},
            "target": {"node": "follower", "port": "slower"},
        },
    ],
}


def the_runs_reported(stderr_text: str) -> "list[dict]":
    parser = MarkerLineParser("FOLLOWER_RAN")
    payloads = (parser.payload_of(line) for line in stderr_text.splitlines())
    return [payload for payload in payloads if payload is not NOT_A_MARKER_LINE]


@pytest.mark.requires_gpu
def test_a_python_reactive_node_fed_by_two_nodes_on_the_beat_runs_once_for_each_tick(
    start_tatolabd_running_project: StartTatolabdRunningProject, tmp_path: Path
):
    """From its first run on: its setup command carries its beat inbound links.

    Mental-revert: a helper that is never told its beat inbound links runs once for each
    message that arrives, with `ctx.tick` unset; one told them only past its setup starts so."""
    project = write_a_hand_written_graph_project(
        tmp_path / "project", GRAPH_OF_A_FOLLOWER_OF_TWO_NODES_ON_THE_BEAT
    )
    tatolabd = start_tatolabd_running_project(project.tatolab_run)
    tatolabd.await_the_latest_project_loaded()
    tatolabd.await_marker("FOLLOWER_RAN", occurrence=RUNS_READ * 3)

    runs = the_runs_reported(tatolabd.stderr_text)
    assert all(run["tick"] is not None for run in runs), (
        f"every run is on a tick, the first ones too: {runs[:10]}"
    )
    first_on_the_beat = next(
        (
            index
            for index, run in enumerate(runs)
            if run["tick"] is not None
            and run["slower"] is not None
            and run["quicker"] is not None
        ),
        None,
    )
    assert first_on_the_beat is not None, f"no run is on a tick reading both ports: {runs[:10]}"
    on_the_beat = runs[first_on_the_beat:][:RUNS_READ]
    ticks = [run["tick"] for run in on_the_beat]
    assert all(tick is not None for tick in ticks), f"every run is on a tick: {on_the_beat}"
    assert all(earlier < later for earlier, later in zip(ticks, ticks[1:])), (
        f"one run for each tick, never two on one: {ticks}"
    )
    for run in on_the_beat:
        for read in (run["quicker"], run["slower"]):
            assert read is None or read <= run["tick"], f"a run read a later tick: {run}"
    on_their_own_tick = [
        run for run in on_the_beat if run["quicker"] == run["tick"] and run["slower"] == run["tick"]
    ]
    assert len(on_their_own_tick) * 10 >= len(on_the_beat) * 9, (
        f"a run on a tick reads on each port what its upstream wrote on that tick: {on_the_beat}"
    )
