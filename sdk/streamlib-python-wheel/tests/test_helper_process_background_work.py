# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A helper-placed node's background work: each report reaches the parent from a thread of its
own, whether or not the node runs a frame, and never holds the thread that made it up."""

import time

import pytest

from helper_process_test_support import PROBE_MODULE, drive_lifecycle_on_a_thread
from tatolab.runtime._background_work_told_to_the_parent import (
    BackgroundWorkToldToTheParent,
)
from tatolab.runtime._node_interpreter_bootstrap import (
    EscalateRequestError,
    ParentProcessBridge,
    load_node_class,
)

pytestmark = pytest.mark.usefixtures(
    "private_iceoryx2_domain_for_this_test_process",
    "log_records_this_process_sends_its_stand_in_parent",
)


def test_a_node_that_runs_no_frame_is_heard_and_a_report_never_waits_for_the_parent(
    stand_in_parent,
):
    """A reactive node with nothing wired in reports a download under way, further on and done.
    The parent hears each state though the node runs no frame, and a report made while the parent
    has not answered the one before returns at once.

    Fail-without-fix: with reports sent as a frame ends, none arrives; with each sent on the
    thread that makes it, the second waits for the parent's answer to the first.
    """
    from helper_process_probes import CONTEXT_THE_IDLE_REACTIVE_PROBE_KEPT

    CONTEXT_THE_IDLE_REACTIVE_PROBE_KEPT.clear()
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    lifecycle_thread = drive_lifecycle_on_a_thread(
        bridge, load_node_class(f"{PROBE_MODULE}:IdleReactiveProbe")
    )

    def the_next_frame_other_than_a_log() -> dict:
        while True:
            frame = stand_in_parent.receive()
            assert frame is not None, "the helper sent the parent nothing"
            if frame.get("op") != "log":
                return frame

    def answer(request: dict) -> None:
        stand_in_parent.send(
            {"rpc": "escalate_response", "request_id": request["request_id"], "result": "ok"}
        )

    stand_in_parent.send({"cmd": "setup", "capability": "full", "ports": {}})
    assert the_next_frame_other_than_a_log() == {"rpc": "ready"}
    stand_in_parent.send({"cmd": "run", "execution": "reactive", "interval_ms": 0})
    ctx = CONTEXT_THE_IDLE_REACTIVE_PROBE_KEPT[0]

    ctx.report_background_work("Downloading room.usdz")
    begun = the_next_frame_other_than_a_log()
    assert begun["op"] == "set_node_background_work"
    assert begun["background_work"] == [{"name": "Downloading room.usdz", "state": "under_way"}]

    reporting_since = time.monotonic()
    for percent in range(1, 100):
        ctx.report_background_work("Downloading room.usdz", share_done=percent / 100)
    assert time.monotonic() - reporting_since < 1.0, "a report waited for the parent"
    answer(begun)

    further_on = the_next_frame_other_than_a_log()
    assert further_on["background_work"] == [
        {"name": "Downloading room.usdz", "state": "under_way", "share_done": 0.99}
    ], "the parent is told the newest report, not every one between"
    answer(further_on)

    ctx.report_background_work_done("Downloading room.usdz")
    ctx.report_background_work_failed("Baking light", "the scene has no light")
    ended = the_next_frame_other_than_a_log()
    if len(ended["background_work"]) == 1:
        answer(ended)
        ended = the_next_frame_other_than_a_log()
    assert ended["background_work"] == [
        {"name": "Downloading room.usdz", "state": "done"},
        {"name": "Baking light", "state": "failed", "failed_because": "the scene has no light"},
    ]
    answer(ended)

    with pytest.raises(ValueError, match="number from 0 to 1"):
        ctx.report_background_work("Downloading room.usdz", share_done=1.5)
    with pytest.raises(ValueError, match="is named in 1 to 200 bytes"):
        ctx.report_background_work("")
    with pytest.raises(ValueError, match="takes the reason"):
        ctx.report_background_work_failed("Baking light", "")

    stand_in_parent.send({"cmd": "stop", "capability": "full"})
    stand_in_parent.send({"cmd": "teardown", "capability": "full"})
    answers = [the_next_frame_other_than_a_log()["rpc"] for _ in range(2)]
    assert answers == ["stopped", "done"]
    lifecycle_thread.join(timeout=5.0)
    assert not lifecycle_thread.is_alive()


def test_a_report_the_parent_refused_is_told_again_and_an_older_one_never_replaces_a_newer():
    asked: "list[list[dict]]" = []

    def request_from_parent(request: dict) -> None:
        asked.append(request["background_work"])
        if len(asked) == 1:
            raise EscalateRequestError("the parent is busy")

    tells = BackgroundWorkToldToTheParent(request_from_parent)
    tells.tell(2, '[{"name": "bake", "state": "done"}]')
    tells.tell(1, '[{"name": "bake", "state": "under_way"}]')
    deadline = time.monotonic() + 5.0
    while len(asked) < 2 and time.monotonic() < deadline:
        time.sleep(0.01)
    time.sleep(0.5)
    assert asked == [[{"name": "bake", "state": "done"}]] * 2


def test_work_done_again_is_told_after_a_report_between_went_unanswered():
    """A report the parent took without answering in time is not what it was last known to hold.

    Fail-without-fix: the last `done` equals the last one the parent answered, so it is never told
    and the parent keeps the work under way."""
    done = '[{"name": "bake", "state": "done"}]'
    under_way = '[{"name": "bake", "state": "under_way"}]'
    asked: "list[str]" = []

    def request_from_parent(request: dict) -> None:
        asked.append(request["background_work"][0]["state"])
        if len(asked) == 1:
            tells.tell(2, under_way)
        if len(asked) == 2:
            tells.tell(3, done)
            raise EscalateRequestError("no answer in time")

    tells = BackgroundWorkToldToTheParent(request_from_parent)
    tells.tell(1, done)
    deadline = time.monotonic() + 5.0
    while len(asked) < 3 and time.monotonic() < deadline:
        time.sleep(0.01)
    assert asked == ["done", "under_way", "done"]
