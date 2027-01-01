# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A speaker fed too slowly, and a microphone, in a recording.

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

#: Until what it costs a speaker to begin is behind it.
SECONDS_TO_SETTLE = 1.5

#: Each long enough for more than two whole seconds of sound, the time one lowest is told in.
SECONDS_FED_IN_TIME = 3.0
SECONDS_FED_TOO_SLOWLY = 3.0

FEEDING_NODE_SOURCE = '''\
"""A node that makes silence as fast as it is played, and far slower once a file says so."""

import time
from pathlib import Path
from typing import Callable

import numpy

from tatolab.sdk import Audio, OutputPin, RuntimeContextLimitedAccess, node

SLOW_NOW = Path(__file__).parent.parent / "slow-now"
SAMPLE_RATE = 48_000
A_BLOCK = numpy.zeros((2, 480), dtype=numpy.float32)
SECONDS_A_BLOCK_LASTS = 0.01
SECONDS_MADE_AHEAD = 0.1


@node(execution="continuous", interval_ms=1)
def Feeds(*, audio: OutputPin[Audio]) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Makes the sound a speaker plays."""
    due = time.monotonic() - SECONDS_MADE_AHEAD
    start_sample = 0

    def make_one_block(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal due, start_sample
        time.sleep(max(0.0, due - time.monotonic()))
        due += SECONDS_A_BLOCK_LASTS * (4 if SLOW_NOW.exists() else 1)
        audio.write(A_BLOCK, start_sample=start_sample, sample_rate=SAMPLE_RATE)
        start_sample += A_BLOCK.shape[1]

    return make_one_block
'''

PROJECT_SOURCE = '''\
from tatolab.microphone import MicrophoneSource
from tatolab.sdk import CompBuilder, graph_generator
from tatolab.speaker import SpeakerSink

from nodes.feeding import Feeds


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    feeds = comp_builder.add(Feeds, name="feeds")
    speaker = comp_builder.add(SpeakerSink, name="speaker")
    comp_builder.connect(feeds.output("audio"), speaker.input("audio"))
    comp_builder.add(MicrophoneSource, name="microphone")
'''

#: Every value either node told, in the order it was so.
VALUES = """
select track.name, counter.ts - trace_start(), counter.value
from counter join track on counter.track_id = track.id
where track.name in ('sound waiting, lowest each second, ms', 'silence played, ms')
order by counter.ts
"""

#: How many times each device block ran in all, and once the feed was slowed, under its node.
BLOCKS = f"""
select node.name, block.name, count(*),
  sum(block.ts - trace_start() >= {int(SECONDS_FED_IN_TIME * 1e9)})
from slice block join track blocks on block.track_id = blocks.id
join track node on blocks.parent_id = node.id
where block.name in ('device takes a block', 'ran dry', 'device hands over a block')
group by node.name, block.name
"""


@pytest.mark.opens_a_default_audio_device(reason="the default microphone and speaker")
def test_a_speaker_fed_too_slowly_shows_its_sound_running_out_and_the_silence_it_played(
    make_tatolab_project: "Callable[..., Any]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    """Fail-without-fix: a recording says nothing of what a sound device was given or gave."""
    project_directory = make_tatolab_project(
        {
            "nodes/__init__.py": "",
            "nodes/feeding.py": FEEDING_NODE_SOURCE,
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
    time.sleep(SECONDS_TO_SETTLE)
    started = local_api.call_tool("start_recording", {"project_id": project_id, "seconds": 30})
    time.sleep(SECONDS_FED_IN_TIME)
    Path(project_directory, "slow-now").touch()
    time.sleep(SECONDS_FED_TOO_SLOWLY)
    local_api.call_tool("stop_recording", {"recording_id": started["recording_id"]})

    def ask(sql: str) -> "list[list[Any]]":
        return local_api.call_tool(
            "query_recording",
            {"recording_id": started["recording_id"], "sql": sql, "at_most": 1000},
        )["rows"]

    told: "dict[str, list[tuple[int, float]]]" = {}
    for name, at_ns, value in ask(VALUES):
        told.setdefault(name, []).append((at_ns, value))

    slowed_at_ns = SECONDS_FED_IN_TIME * 1e9
    lowest = [value for _, value in told["sound waiting, lowest each second, ms"]]
    assert max(lowest) > 10, f"fed in time, sound was waiting: {told}"
    assert lowest[-1] == 0, f"fed too slowly, none was left: {told}"
    silence = told["silence played, ms"]
    assert [value for _, value in silence] == sorted(value for _, value in silence), told
    before = [value for at_ns, value in silence if at_ns < slowed_at_ns]
    after = [value for at_ns, value in silence if at_ns >= slowed_at_ns]
    assert after[-1] - after[0] > 1_000, told
    assert not before or before[-1] - before[0] < 200, told

    blocks = {(node, block): counts for node, block, *counts in ask(BLOCKS)}
    taken, _ = blocks["main-speaker", "device takes a block"]
    handed_over, _ = blocks["main-microphone", "device hands over a block"]
    ran_dry, ran_dry_once_slowed = blocks["main-speaker", "ran dry"]
    assert taken > 100 and handed_over > 100, blocks
    assert ran_dry_once_slowed > 50, blocks
    assert ran_dry - ran_dry_once_slowed < 20, blocks
