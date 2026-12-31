# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The messages Python nodes, each in a process of its own, send one another, and when their threads
ran, in a recording.

Asserted from outside, off the runtime's own answers about the recording it saved.
"""

from __future__ import annotations

import time
from collections.abc import Callable
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from project_runs_on_tatolabd import TatolabRunOfAProject
from runtime_process_under_test import ENGINE_STARTED_LOG_LINE

pytestmark = pytest.mark.requires_gpu

SECONDS_RECORDED = 2.0

COUNTING_NODES_SOURCE = '''\
"""A node that counts, one that reads each count, and one that reads the newest now and then."""

import time
from typing import Annotated, Callable

from tatolab.sdk import InputPin, OutputPin, RuntimeContextLimitedAccess, StreamDelivery, node


@node(execution="continuous")
def Counts(*, count: OutputPin[int]) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Counts its runs."""
    counted = 0

    def on_the_beat(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal counted
        counted += 1
        count.write(counted)

    return on_the_beat


@node(execution="reactive")
def ReadsEach(
    *, count: InputPin[Annotated[int, StreamDelivery("ordered")]]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads each count."""

    def each_run(ctx: RuntimeContextLimitedAccess) -> None:
        count.read()

    return each_run


@node(execution="continuous")
def ReadsTheNewestNowAndThen(
    *, count: InputPin[Annotated[int, StreamDelivery("newest")]], twice: OutputPin[int]
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Reads the newest count each tenth of a second."""

    def slowly(ctx: RuntimeContextLimitedAccess) -> None:
        count.read()
        time.sleep(0.1)

    return slowly
'''

COUNTING_PROJECT_SOURCE = '''\
from tatolab.sdk import CompBuilder, graph_generator

from nodes.counting import Counts, ReadsEach, ReadsTheNewestNowAndThen


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    counts = comp_builder.add(Counts, name="counts")
    for name in ("first", "second"):
        each = comp_builder.add(ReadsEach, name=name)
        comp_builder.connect(counts.output("count"), each.input("count"))
    slow = comp_builder.add(ReadsTheNewestNowAndThen, name="slow")
    comp_builder.connect(counts.output("count"), slow.input("count"))
'''

#: Each arrow, by the node at its far end: a run, or a mark under the node.
ARROWS_BY_READER = """
select coalesce(node.name, track.name) as reader, count(*), count(distinct flow.slice_out),
       min(read.ts - sent.ts)
from flow join slice sent on flow.slice_out = sent.id join slice read on flow.slice_in = read.id
join track on read.track_id = track.id
left join track node on track.parent_id = node.id and track.name = 'messages'
where sent.name = 'main-counts' group by reader order by reader
"""

#: Each run of the slow node, how long it took and how much of that its thread was on a core.
RUNS_OF_THE_SLOW_NODE = """
with on_a_core as (
  select time.ts, time.dur from slice time join track on time.track_id = track.id
  join track threads on track.parent_id = threads.id
  where threads.name = 'this project''s threads' and track.name = 'main-slow'
    and time.name glob 'core *'
)
select run.dur, sum(min(run.ts + run.dur, on_a_core.ts + on_a_core.dur) - max(run.ts, on_a_core.ts)),
       min(extract_arg(run.arg_set_id, 'debug.core_it_began_on'))
from slice run join on_a_core
  on on_a_core.ts < run.ts + run.dur and on_a_core.ts + on_a_core.dur > run.ts
where run.name = 'main-slow' group by run.id
"""


def test_each_message_is_an_arrow_to_each_node_that_read_it_and_one_passed_over_is_marked(
    make_tatolab_project: "Callable[..., Any]",
    start_tatolabd: "Callable[..., TatolabdUnderTest]",
):
    """Fail-without-fix: nothing in a recording says which run a node's input came from."""
    project_directory = make_tatolab_project(
        {
            "nodes/__init__.py": "",
            "nodes/counting.py": COUNTING_NODES_SOURCE,
            "comps.py": COUNTING_PROJECT_SOURCE,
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
    assert saved["events_lost"] == 0, saved

    def ask(sql: str) -> "list[list[Any]]":
        return local_api.call_tool(
            "query_recording",
            {"recording_id": started["recording_id"], "sql": sql, "at_most": 100},
        )["rows"]

    [[sends]] = ask("select count(*) from slice where name = 'main-counts'")
    assert sends > 30
    arrows = {reader: (count, senders, soonest) for reader, count, senders, soonest in ask(ARROWS_BY_READER)}
    assert set(arrows) == {"main-first", "main-second", "main-slow"}, arrows
    for reader in ("main-first", "main-second"):
        assert abs(arrows[reader][0] - sends) <= 2, arrows
    for count, senders, soonest in arrows.values():
        assert count == senders, "a reader reads a message once"
        assert soonest >= 0, "no message is read before it is sent"

    passed_over = ask(
        "select extract_arg(mark.arg_set_id, 'debug.channel'), "
        "extract_arg(mark.arg_set_id, 'debug.input'), "
        "sum(extract_arg(mark.arg_set_id, 'debug.messages')) "
        "from slice mark join track on mark.track_id = track.id "
        "join track node on track.parent_id = node.id "
        "where mark.name = 'messages passed over' and node.name = 'main-slow' group by 1, 2"
    )
    [[channel, its_input, how_many]] = passed_over
    assert (channel, its_input) == ("main-counts/count", "count")
    # The first read after the recording began, and what waited as it ended, are in neither count.
    assert abs(how_many + arrows["main-slow"][0] - sends) <= 10, (how_many, arrows, sends)
    assert ask(
        "select count(*) from slice join flow on flow.slice_in = slice.id "
        "where slice.name = 'messages passed over'"
    ) == [[0]]

    [[threads_on_cores]] = ask(
        "select extract_arg(arg_set_id, 'debug.threads_on_cores') from slice "
        "where name = 'Recording'"
    )
    if threads_on_cores == "as_each_run_began_and_ended":
        return  # This machine lets an ordinary user see no more.
    assert threads_on_cores == "at_each_switch"
    slow_runs = ask(RUNS_OF_THE_SLOW_NODE)
    assert len(slow_runs) > 10, slow_runs
    for took_ns, on_a_core_ns, core_it_began_on in slow_runs:
        assert took_ns - on_a_core_ns >= 95_000_000, "it sleeps 100 ms, off every core"
        assert core_it_began_on is not None
