# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A helper-placed node's contents: each report reaches the parent, and the parent's edit of
them is answered with the input value the node's editor names, or refused."""

import pytest

from helper_process_test_support import PROBE_MODULE, drive_lifecycle_on_a_thread
from tatolab.runtime import _engine
from tatolab.runtime._node_interpreter_bootstrap import (
    ParentProcessBridge,
    load_node_class,
)

pytestmark = pytest.mark.usefixtures(
    "private_iceoryx2_domain_for_this_test_process",
    "log_records_this_process_sends_its_stand_in_parent",
)


def test_a_node_reports_its_contents_and_answers_an_edit_of_them_or_refuses_one(stand_in_parent):
    """A node's `report_contents` reaches the parent as `set_node_contents` each time it
    reports anew, and an `edit_contents` is answered with the input value its editor names, or
    refused in the editor's words.

    Fail-without-fix: no `set_node_contents` arrives, or `edit_contents` goes unanswered and
    the parent waits out its edit.
    """
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    lifecycle_thread = drive_lifecycle_on_a_thread(
        bridge, load_node_class(f"{PROBE_MODULE}:ContentsProbe")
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
    stand_in_parent.send({"cmd": "run", "execution": "continuous", "interval_ms": 20})

    contents = the_next_frame_other_than_a_log()
    assert contents["op"] == "set_node_contents"
    assert contents["contents"] == [{"path": "/Box", "kind": "Cube", "properties": {"x": 0.0}}]
    answer(contents)

    stand_in_parent.send(
        {"cmd": "edit_contents", "command_id": 41, "edit": {"path": "/Box", "properties": {"x": 3}}}
    )
    stand_in_parent.send({"cmd": "edit_contents", "command_id": 42, "edit": {"path": "/Sphere"}})
    answers = {}
    while len(answers) < 2:
        frame = the_next_frame_other_than_a_log()
        if frame.get("op") == "set_node_contents":
            answer(frame)
            continue
        answers[frame["command_id"]] = frame
    assert answers[41] == {"rpc": "contents_edited", "command_id": 41, "input_values": {"layout": "x=3"}}
    assert answers[42] == {
        "rpc": "contents_edit_refused",
        "command_id": 42,
        "reason": "the probe holds no /Sphere",
    }

    stand_in_parent.send({"cmd": "stop", "capability": "full"})
    stand_in_parent.send({"cmd": "teardown", "capability": "full"})
    ends = []
    while len(ends) < 2:
        frame = the_next_frame_other_than_a_log()
        if frame.get("op") == "set_node_contents":
            answer(frame)
            continue
        ends.append(frame["rpc"])
    assert ends == ["stopped", "done"]
    lifecycle_thread.join(timeout=5.0)
    assert not lifecycle_thread.is_alive()


def test_the_rows_a_node_holds_are_read_once_for_each_report():
    """The rows are handed over where the node reported since, and not at each later frame: a
    scene of 47,000 prims has megabytes of them, which took 16 ms of every frame to copy.
    """
    ctx = _engine.open_runtime_context_full_access_for_helper_process(
        _engine.open_node_link_data_access_for_helper_process(), "runtime-under-test", "scene-1"
    )
    assert _engine.contents_report_on_runtime_context(ctx, 0) is None

    ctx.report_contents([{"path": "/Box", "kind": "Cube"}])
    assert _engine.contents_report_on_runtime_context(ctx, 0) == (
        1,
        '[{"path": "/Box", "kind": "Cube"}]',
    )
    assert _engine.contents_report_on_runtime_context(ctx, 1) is None

    ctx.report_contents(None)
    assert _engine.contents_report_on_runtime_context(ctx, 1) == (2, None)
