# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only


from __future__ import annotations

import os
import time
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from local_api_client import LocalApiClient
from platform_the_suite_runs_on import HOW_A_PROCESS_KILLED_AT_ONCE_ENDED, kill_process_at_once
from runtime_process_under_test import ENGINE_STARTED_LOG_LINE
from project_runs_on_tatolabd import TatolabRunOfAProject

pytestmark = pytest.mark.requires_gpu

# How long a count has to reach `graph` once bags are flowing. A helper's first
# bag is a cold spawn plus an import away.
COUNT_TIMEOUT_SECONDS = 30.0

# The helper-link ceiling the node runs under, lowered so an over-ceiling bag is
# cheap to build, and a bag comfortably past it.
HELPER_LINK_CEILING_BYTES = 64 * 1024
OVERSIZED_BAG_PADDING_BYTES = 256 * 1024

LOSS_COUNTING_NODES_MODULE = "nodes.loss_counting"
LOSS_COUNTING_NODES_SOURCE = f'''\
"""A source faster than its ordered consumer, and a port that writes past its ceiling."""

import json
import os
import time

from typing import Annotated, Callable

from tatolab.sdk import (
    EncodedVideo,
    InputPin,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    log,
    node,
)

BAGS_PER_TICK = 20
TICKS_PER_OVERSIZED_BAG = 50


@node(execution="continuous", interval_ms=1)
def FastBagSource(
    *,
    bags: OutputPin[EncodedVideo],
    oversized_bags: OutputPin[EncodedVideo],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Writes far faster than `SlowOrderedSink` reads, and now and then a message no
    helper link can carry."""

    ticks = 0

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal ticks
        ticks += 1
        for message_index in range(BAGS_PER_TICK):
            bags.write(
                bytes([ticks % 256, message_index]),
                starts_group=message_index == 0,
            )
        if ticks % TICKS_PER_OVERSIZED_BAG == 0:
            oversized_bags.write(bytes({OVERSIZED_BAG_PADDING_BYTES}))

    return each_frame


@node(execution="reactive")
def SlowOrderedSink(
    *,
    bags: InputPin[Annotated[EncodedVideo, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Takes every message in order, far slower than they arrive, and says once
    what its reads were told: a loss on its link, and a message continuing a
    group."""

    lost_told_so_far = 0
    a_message_continuing_a_group_arrived = False
    reported_what_its_reads_were_told = False

    log.info("MARKER:SLOW_SINK_PID " + json.dumps({{"pid": os.getpid()}}))

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal a_message_continuing_a_group_arrived, lost_told_so_far, reported_what_its_reads_were_told
        message = bags.read_message()
        if message is None:
            return
        lost_told_so_far += message.lost_since_last_read
        if not message.starts_group:
            a_message_continuing_a_group_arrived = True
        if (
            message.lost_since_last_read > 0
            and a_message_continuing_a_group_arrived
            and not reported_what_its_reads_were_told
        ):
            reported_what_its_reads_were_told = True
            log.info(
                "MARKER:SLOW_SINK_TOLD_OF_A_LOSS "
                + json.dumps(
                    {{
                        "lost_since_last_read": message.lost_since_last_read,
                        "lost_told_so_far": lost_told_so_far,
                        "inbound_link": message.inbound_link,
                        "sink_pid": os.getpid(),
                    }}
                )
            )
        time.sleep(0.05)

    return each_frame


@node(execution="reactive")
def NewestSink(
    *,
    bags: InputPin[Annotated[EncodedVideo, StreamDelivery("newest")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Drains whatever reaches it."""

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        bags.read()

    return each_frame


@node(execution="reactive")
def SlowNewestSink(
    *,
    bags: InputPin[Annotated[EncodedVideo, StreamDelivery("newest")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Takes the newest message only, far less often than they arrive."""

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        bags.read()
        time.sleep(0.05)

    return each_frame


@node(execution="reactive")
def NeverReadingSink(
    *,
    bags: InputPin[Annotated[EncodedVideo, StreamDelivery("ordered")]],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Is woken by its input and never reads it."""

    def each_frame(ctx: RuntimeContextLimitedAccess) -> None:
        time.sleep(0.05)

    return each_frame
'''

LOSS_COUNTING_STREAM_SOURCE = f'''\
from tatolab.sdk import CompBuilder, graph_generator

from {LOSS_COUNTING_NODES_MODULE} import (
    FastBagSource,
    NeverReadingSink,
    NewestSink,
    SlowNewestSink,
    SlowOrderedSink,
)


@graph_generator
def main(comp_builder: CompBuilder) -> None:
    source = comp_builder.add(FastBagSource, name="source")
    slow_sink = comp_builder.add(SlowOrderedSink, name="slow-sink")
    oversized_sink = comp_builder.add(NewestSink, name="oversized-sink")
    slow_newest_sink = comp_builder.add(SlowNewestSink, name="slow-newest-sink")
    never_reading_sink = comp_builder.add(NeverReadingSink, name="never-reading-sink")
    comp_builder.connect(source.output("bags"), slow_sink.input("bags"))
    comp_builder.connect(source.output("bags"), slow_newest_sink.input("bags"))
    comp_builder.connect(source.output("bags"), never_reading_sink.input("bags"))
    comp_builder.connect(source.output("oversized_bags"), oversized_sink.input("bags"))
'''

APP_PROCESS_METRICS_KEYS = {
    "frames_dropped",
    "dropped_bags_by_link",
    "refused_bags_by_output_port",
    "written_bags_by_output_port",
}


def node_named(graph: "dict[str, Any]", name: str) -> "dict[str, Any]":
    """The one node carrying `name`, or a failure naming what is there."""
    matches = [node for node in graph["nodes"] if node["name"] == name]
    assert len(matches) == 1, (
        f"expected exactly one node named {name!r}; graph names "
        f"{[node['name'] for node in graph['nodes']]}"
    )
    return matches[0]


@dataclass(frozen=True)
class LossCountingProjectRunning:
    """The loss-counting project, run on this test's `tatolabd`."""

    tatolabd: TatolabdUnderTest
    local_api: LocalApiClient
    project_id: str

    def graph(self) -> "dict[str, Any]":
        """The comp's live graph."""
        return self.local_api.graph(self.project_id)

    def metrics_of(self, name: str) -> "dict[str, Any]":
        """What `graph` renders under `name`'s `metrics`, or `{}` for no key."""
        return node_named(self.graph(), name)["components"].get("metrics", {})


def await_metrics_satisfying(
    loss_counting_stream: LossCountingProjectRunning,
    name: str,
    satisfied: "Callable[[dict[str, Any]], bool]",
    awaited: str,
) -> "dict[str, Any]":
    """Poll `graph` until `name`'s metrics satisfy `satisfied`."""
    deadline = time.monotonic() + COUNT_TIMEOUT_SECONDS
    metrics: "dict[str, Any]" = {}
    while time.monotonic() < deadline:
        metrics = loss_counting_stream.metrics_of(name)
        if satisfied(metrics):
            return metrics
        time.sleep(0.2)
    raise AssertionError(
        f"{name!r} never rendered {awaited} within {COUNT_TIMEOUT_SECONDS}s; "
        f"its metrics were {metrics}\n{loss_counting_stream.tatolabd.recent_stderr()}"
    )


def launch_the_loss_counting_node(
    make_tatolab_project: "Callable[..., Any]", start_tatolabd: "Callable[..., TatolabdUnderTest]"
) -> LossCountingProjectRunning:
    project_directory = make_tatolab_project(
        {
            "nodes/__init__.py": "",
            "nodes/loss_counting.py": LOSS_COUNTING_NODES_SOURCE,
            "comps.py": LOSS_COUNTING_STREAM_SOURCE,
        }
    )
    tatolabd = start_tatolabd(
        extra_environment={
            "STREAMLIB_MAX_PAYLOAD_BYTES_PER_CHANNEL_UNTRUSTED_SESSION": str(HELPER_LINK_CEILING_BYTES)
        },
    )
    tatolab_run = tatolabd.run_project(
        TatolabRunOfAProject(working_directory=project_directory)
    )
    project_id = tatolab_run.await_loaded()["project_id"]
    tatolabd.await_stderr_containing(ENGINE_STARTED_LOG_LINE)
    return LossCountingProjectRunning(
        tatolabd=tatolabd, local_api=tatolabd.local_api_client(), project_id=project_id
    )


def the_link_into(graph: "dict[str, Any]", name: str) -> str:
    """The id of the one link into `name`."""
    node_named(graph, name)
    link_ids = [link["id"] for link in graph["links"] if link["target"]["node"] == name]
    assert len(link_ids) == 1, f"expected one link into {name!r}: {graph['links']}"
    return link_ids[0]


def any_dropped_bags_on(link_id: str) -> "Callable[[dict[str, Any]], bool]":
    return lambda metrics: metrics.get("dropped_bags_by_link", {}).get(link_id, 0) > 0


def test_an_overrun_helper_placed_ordered_destination_renders_its_dropped_bags_per_link(
    make_tatolab_project, start_tatolabd
):
    """A Python `ordered` consumer far slower than its producer loses bags in
    its own process, and its node renders them on the link they were lost on,
    under exactly the keys a native node's `metrics` carries.

    Fail-without-fix: attach no metrics for a helper-placed destination and the
    node renders no `metrics` key however many bags its helper lost.
    """
    loss_counting_stream = launch_the_loss_counting_node(make_tatolab_project, start_tatolabd)
    link_id = the_link_into(loss_counting_stream.graph(), "slow-sink")

    metrics = await_metrics_satisfying(
        loss_counting_stream, "slow-sink", any_dropped_bags_on(link_id), f"dropped bags on {link_id}"
    )

    assert set(metrics) == APP_PROCESS_METRICS_KEYS, metrics
    assert list(metrics["dropped_bags_by_link"]) == [link_id]
    assert metrics["frames_dropped"] == metrics["dropped_bags_by_link"][link_id]
    assert metrics["refused_bags_by_output_port"] == {}


def test_a_link_says_how_many_messages_were_read_passed_over_dropped_and_wait(
    make_tatolab_project, start_tatolabd
):
    """Fail-without-fix: count what a `newest` read drains as read, and a node that reads 20 of the
    thousands of messages a second it is sent looks as if it read them all."""
    loss_counting_stream = launch_the_loss_counting_node(make_tatolab_project, start_tatolabd)

    def messages_into(name: str) -> "dict[str, int]":
        graph = loss_counting_stream.graph()
        link_id = the_link_into(graph, name)
        return next(
            link["components"]["messages"] for link in graph["links"] if link["id"] == link_id
        )

    deadline = time.monotonic() + COUNT_TIMEOUT_SECONDS
    ordered, newest = messages_into("slow-sink"), messages_into("slow-newest-sink")
    while (ordered["dropped"] == 0 or newest["read"] < 10) and time.monotonic() < deadline:
        time.sleep(0.2)
        ordered, newest = messages_into("slow-sink"), messages_into("slow-newest-sink")

    for messages in (ordered, newest):
        assert messages["sent"] == sum(
            messages[what_became] for what_became in ("read", "passed_over", "dropped", "waiting")
        ), messages
    assert ordered["dropped"] > ordered["read"] > 0, ordered
    assert ordered["passed_over"] == 0, ordered
    assert ordered["first_drop_noticed_ms_ago"] >= 0, ordered
    assert newest["passed_over"] > newest["read"] >= 10, newest
    assert newest["dropped"] == 0, newest
    assert "first_drop_noticed_ms_ago" not in newest, newest

    written = loss_counting_stream.metrics_of("source")["written_bags_by_output_port"]["bags"]
    sent_after = messages_into("slow-newest-sink")["sent"]
    assert newest["sent"] < written + 1, (newest, written)
    assert sent_after > written * 0.5, (
        f"the link counts what the source sent on it: {sent_after} of {written}"
    )

    unread = messages_into("never-reading-sink")
    assert unread["read"] == unread["passed_over"] == unread["dropped"] == 0, unread
    assert unread["waiting"] > written * 0.5, (
        f"what the source sent a reader that never reads waits: {unread} of {written}"
    )


def test_a_helper_placed_ordered_reader_is_told_its_links_losses_and_the_group_flag(
    make_tatolab_project, start_tatolabd
):
    """A Python `ordered` consumer in its own helper process is told, on the read
    after a loss, how many messages its link lost, and reads the group flag its
    producer wrote — `starts_group=False` included — across the two processes.

    Fail-without-fix: leave `read_message` telling no loss, or drop the flag on
    the helper's read path, and the sink never reports what its reads were told.
    """
    loss_counting_stream = launch_the_loss_counting_node(make_tatolab_project, start_tatolabd)
    tatolabd = loss_counting_stream.tatolabd
    link_id = the_link_into(loss_counting_stream.graph(), "slow-sink")
    slow_sink_pid = tatolabd.await_marker("SLOW_SINK_PID")["pid"]

    told = tatolabd.await_marker("SLOW_SINK_TOLD_OF_A_LOSS", timeout=COUNT_TIMEOUT_SECONDS)

    assert told["sink_pid"] == slow_sink_pid
    assert told["sink_pid"] != os.getpid()
    assert told["lost_since_last_read"] > 0
    assert told["inbound_link"].endswith("/bags"), told
    dropped_on_the_link = loss_counting_stream.metrics_of("slow-sink")["dropped_bags_by_link"][
        link_id
    ]
    assert dropped_on_the_link >= told["lost_told_so_far"], (
        "a read is told only of losses the link counted, and the count `graph` renders is "
        f"never zeroed: told {told['lost_told_so_far']}, graph renders {dropped_on_the_link}"
    )


def test_a_helper_placed_producers_write_refused_at_the_ceiling_renders_on_its_output_port(
    make_tatolab_project, start_tatolabd
):
    """A Python producer's bag past its helper link's ceiling is refused in its
    own process, never raised, and its node renders the refusal on the port
    that refused it — not on the destination's link, which never saw the bag.

    Fail-without-fix: count the refusal in the helper and mirror nothing, and
    the producer's `refused_bags_by_output_port` stays at zero.
    """
    loss_counting_stream = launch_the_loss_counting_node(make_tatolab_project, start_tatolabd)

    metrics = await_metrics_satisfying(
        loss_counting_stream,
        "source",
        lambda metrics: metrics.get("refused_bags_by_output_port", {}).get("oversized_bags", 0) > 0,
        "a refused bag on `oversized_bags`",
    )

    assert set(metrics) == APP_PROCESS_METRICS_KEYS, metrics
    assert metrics["refused_bags_by_output_port"]["bags"] == 0
    assert metrics["written_bags_by_output_port"]["bags"] > 0, (
        "the bags the helper sent render on the port that sent them"
    )
    assert metrics["dropped_bags_by_link"] == {}, "the source has no inbound link"
    graph = loss_counting_stream.graph()
    assert loss_counting_stream.metrics_of("oversized-sink")["dropped_bags_by_link"] == {
        the_link_into(graph, "oversized-sink"): 0
    }, "a bag refused before it reached any link is no loss on the destination's link"
    loss_counting_stream.tatolabd.await_stderr_containing("refused a", timeout=COUNT_TIMEOUT_SECONDS)


def test_a_killed_helper_is_restarted_and_its_counts_keep_counting_from_where_it_died(
    make_tatolab_project, start_tatolabd
):
    loss_counting_stream = launch_the_loss_counting_node(make_tatolab_project, start_tatolabd)
    tatolabd = loss_counting_stream.tatolabd
    link_id = the_link_into(loss_counting_stream.graph(), "slow-sink")
    await_metrics_satisfying(
        loss_counting_stream, "slow-sink", any_dropped_bags_on(link_id), f"dropped bags on {link_id}"
    )
    slow_sink_pid = tatolabd.await_marker("SLOW_SINK_PID")["pid"]

    kill_process_at_once(slow_sink_pid)
    tatolabd.await_stderr_containing("its helper process (pid=", timeout=COUNT_TIMEOUT_SECONDS)
    counted_after_the_kill = loss_counting_stream.metrics_of("slow-sink")["dropped_bags_by_link"][
        link_id
    ]
    restarted_slow_sink_pid = tatolabd.await_marker(
        "SLOW_SINK_PID", occurrence=2, timeout=COUNT_TIMEOUT_SECONDS
    )["pid"]

    assert restarted_slow_sink_pid != slow_sink_pid, "the restart is a new helper process"
    deadline = time.monotonic() + COUNT_TIMEOUT_SECONDS
    slow_sink = node_named(loss_counting_stream.graph(), "slow-sink")
    while slow_sink["components"]["state"] != "Running" and time.monotonic() < deadline:
        time.sleep(0.2)
        slow_sink = node_named(loss_counting_stream.graph(), "slow-sink")
    assert slow_sink["components"]["state"] == "Running", slow_sink
    restarts = slow_sink["components"]["helper_process_restarts"]
    assert restarts["restart_count"] == 1, restarts
    assert HOW_A_PROCESS_KILLED_AT_ONCE_ENDED in restarts["last_exit_reason"], restarts
    counted_once_running_again = loss_counting_stream.metrics_of("slow-sink")[
        "dropped_bags_by_link"
    ][link_id]
    assert counted_once_running_again >= counted_after_the_kill, (
        f"the link's losses went backwards at the restart: {counted_after_the_kill} at the "
        f"kill, {counted_once_running_again} once the new helper ran"
    )
    after_the_restart = await_metrics_satisfying(
        loss_counting_stream,
        "slow-sink",
        lambda metrics: metrics["dropped_bags_by_link"][link_id] > counted_after_the_kill,
        f"dropped bags on {link_id} past the {counted_after_the_kill} counted at the kill",
    )
    assert set(after_the_restart) == APP_PROCESS_METRICS_KEYS, after_the_restart

    slow_sink_uuid = next(
        rendered["id"]
        for rendered in loss_counting_stream.graph()["nodes"]
        if rendered["name"] == "slow-sink"
    )
    loss_counting_stream.local_api.call_tool(
        "remove_node",
        {
            "comp": loss_counting_stream.local_api.the_comp_placed_alone(loss_counting_stream.project_id),
            "node": slow_sink_uuid,
            "mode": "live",
        },
    )
    assert all(
        rendered["name"] != "slow-sink" for rendered in loss_counting_stream.graph()["nodes"]
    ), "a removed node, and the counts on it, go with it"
