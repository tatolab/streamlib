# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The parent bridge a helper process speaks: frames, log records, the
releases an answer it stopped waiting on owes, and the escalate socket it
inherits.

Everything here drives the helper's own halves against a stand-in parent, so
what the loop does is asserted directly rather than inferred from a running
graph.
"""

import gc
import os
import socket
import sys
import threading
import time
from typing import cast

import pytest

from helper_process_test_support import (
    PROBE_MODULE,
    drive_lifecycle_on_a_thread,
)
from tatolab.runtime import _engine
from tatolab.runtime import _parent_process_bridge as parent_process_bridge
from tatolab.runtime import _node_interpreter_bootstrap as node_interpreter_bootstrap
from tatolab.runtime._node_interpreter_bootstrap import (
    ParentProcessBridge,
    ParentProcessLogSink,
    load_node_class,
)
from tatolab.sdk import monotonic_now_ns

pytestmark = pytest.mark.usefixtures(
    "private_iceoryx2_domain_for_this_test_process",
    "log_records_this_process_sends_its_stand_in_parent",
)


def test_a_frame_written_by_the_parent_arrives_as_a_lifecycle_command(
    stand_in_parent,
):
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    stand_in_parent.send({"cmd": "stop", "capability": "full"})
    assert bridge.next_lifecycle_command() == {
        "cmd": "stop",
        "capability": "full",
        "command_id": 1,
    }


def test_an_escalate_response_never_reaches_the_lifecycle_queue(stand_in_parent):
    """Frames are classified on their `rpc` tag. Route escalate traffic to the
    lifecycle queue instead and the next `setup` handshake reads a GPU reply
    where it expected `ready`."""
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    stand_in_parent.send({"rpc": "escalate_response", "request_id": "r-1", "result": "ok"})
    stand_in_parent.send({"cmd": "teardown"})
    assert bridge.next_lifecycle_command() == {"cmd": "teardown", "command_id": 1}


def test_an_interrupt_from_the_parent_reaches_a_main_thread_asleep_in_a_callback(
    stand_in_parent,
):
    """Windows has no signal the parent can send, so the bridge's reader raises it."""
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    stand_in_parent.send({"cmd": "teardown"})
    with pytest.raises(KeyboardInterrupt):
        stand_in_parent.send({"cmd": "interrupt"})
        time.sleep(30)
    command = bridge.next_lifecycle_command()
    assert command is not None and command["cmd"] == "teardown"


def test_a_closed_channel_surfaces_as_a_command_of_none(stand_in_parent):
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    stand_in_parent.close()
    assert bridge.next_lifecycle_command() is None


def test_a_log_record_rides_the_escalate_log_op_to_the_parent(stand_in_parent):
    """A helper has no engine in it, so `tatolab.sdk.log` cannot hand a record to
    one — it travels to the parent's pipeline as a fire-and-forget escalate op."""
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    sink = ParentProcessLogSink(bridge, "P-helper-test")
    before = monotonic_now_ns()
    sink("info", "a frame arrived", {"width": 1920})
    after = monotonic_now_ns()

    record = stand_in_parent.receive()
    assert record["rpc"] == "escalate_request"
    assert record["op"] == "log"
    assert record["source"] == "python"
    assert record["level"] == "info"
    assert record["message"] == "a frame arrived"
    assert record["node_run_id"] == "P-helper-test"
    assert record["attrs"] == {"width": 1920}
    assert record["intercepted"] is False
    assert before <= int(record["emitted_at_monotonic_ns"]) <= after


def test_log_sequence_numbers_are_per_process_monotonic(stand_in_parent):
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    sink = ParentProcessLogSink(bridge, "P-helper-test")
    sink("info", "first", None)
    sink("info", "second", None)
    assert int(stand_in_parent.receive()["source_seq"]) == 1
    assert int(stand_in_parent.receive()["source_seq"]) == 2


class StandInBridgeWatchingTheSequenceLock:
    """A bridge that records whether the sink still held its sequence lock.

    The race this guards is not reproducible on demand — CPython rarely
    switches threads between numbering a record and writing it — so the test
    below asserts the invariant that makes the race impossible instead of
    trying to lose it.
    """

    def __init__(self, sequence_lock_of_the_sink_under_test) -> None:
        self._sequence_lock = sequence_lock_of_the_sink_under_test
        self.frames_sent_without_the_sequence_lock: "list[dict]" = []
        self.sequence_numbers_sent: "list[int]" = []
        self._order_lock = threading.Lock()

    def send(self, message: dict) -> None:
        # `locked()` is true for any holder, and the only thread that can be
        # inside this call is the one that took it.
        holding_the_sequence_lock = self._sequence_lock.locked()
        with self._order_lock:
            if not holding_the_sequence_lock:
                self.frames_sent_without_the_sequence_lock.append(message)
            self.sequence_numbers_sent.append(int(message["source_seq"]))


def test_a_record_goes_out_under_the_lock_that_numbered_it(stand_in_parent):
    """A helper has two threads sending records — its node's and the
    engine-log forwarder's — and one sequence between them. A number taken
    before a frame that goes out after the next one's would put the sequence
    backwards on the wire, where a reader reads a step backwards as a new
    helper process and a jump as records lost. Numbering and sending under one
    lock is what makes that impossible.

    Fail-without-fix: number under the lock and send outside it, and every
    frame here arrives with the lock already released.
    """
    sink = ParentProcessLogSink(
        cast(ParentProcessBridge, None), "P-helper-test"
    )
    bridge = StandInBridgeWatchingTheSequenceLock(sink._sequence_lock)
    sink._bridge = cast(ParentProcessBridge, bridge)
    records_each_sender_sends = 20

    def send_the_nodes_records() -> None:
        for _ in range(records_each_sender_sends):
            sink("info", "from the node", None)

    def send_the_forwarders_records() -> None:
        for _ in range(records_each_sender_sends):
            sink.send_a_captured_engine_record(
                {
                    "level": "warn",
                    "target": "iceoryx2",
                    "message": "from the forwarder",
                    "pipeline_id": None,
                    "node_run_id": None,
                    "rhi_op": None,
                    "attrs": {},
                    "emitted_at_wall_clock_nanoseconds": 1_700_000_000_000_000_000,
                    "emitted_at_monotonic_nanoseconds": 1_000,
                }
            )

    senders = [
        threading.Thread(target=send_the_nodes_records),
        threading.Thread(target=send_the_forwarders_records),
    ]
    for sender in senders:
        sender.start()
    for sender in senders:
        sender.join(timeout=30.0)
        assert not sender.is_alive()

    assert not bridge.frames_sent_without_the_sequence_lock, (
        "a record numbered under the lock and sent outside it can reach the parent "
        "after a later one: "
        f"{bridge.frames_sent_without_the_sequence_lock}"
    )
    assert bridge.sequence_numbers_sent == list(
        range(1, records_each_sender_sends * 2 + 1)
    ), (
        "one sequence covers both senders, climbing in wire order with no number "
        f"spent twice: {bridge.sequence_numbers_sent}"
    )


@pytest.mark.parametrize(
    ("escalate_op", "release_op", "released_id_field"),
    [
        ("acquire_pixel_buffer", "release_handle", "handle_id"),
        ("acquire_storage_buffer", "release_handle", "handle_id"),
        ("register_acceleration_structure_blas", "release_handle", "handle_id"),
    ],
)
def test_what_an_answer_the_helper_stopped_waiting_on_created_is_released(
    stand_in_parent, escalate_op, release_op, released_id_field
):
    """An escalate keeps running in the app process after the helper's wait
    for it ends, and what its answer creates belongs to nobody.

    Fail-without-fix: the late answer is logged as one nothing waits on and
    dropped, so no release reaches the parent and what it created stays until
    the helper stops.
    """
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    with pytest.raises(node_interpreter_bootstrap.EscalateRequestError):
        bridge.request_from_parent({"op": escalate_op}, timeout_seconds=0.1)
    request = stand_in_parent.receive()
    assert request["op"] == escalate_op

    stand_in_parent.send(
        {
            "rpc": "escalate_response",
            "request_id": request["request_id"],
            "result": "ok",
            "handle_id": "created-after-the-wait-ended",
        }
    )

    release = stand_in_parent.receive()
    assert release is not None, "nothing released what the late answer created"
    assert release["op"] == release_op
    assert release[released_id_field] == "created-after-the-wait-ended"


def ask_on_a_thread(bridge, op: str, timeout_seconds: float):
    """Ask the parent for `op` on a thread; the thread, and the answer or the refusal it ends
    with, once it has ended."""
    ended_with: "list[object]" = []

    def ask() -> None:
        try:
            ended_with.append(bridge.request_from_parent({"op": op}, timeout_seconds=timeout_seconds))
        except node_interpreter_bootstrap.EscalateRequestError as refused:
            ended_with.append(refused)

    asking = threading.Thread(target=ask, daemon=True)
    asking.start()
    return asking, ended_with


@pytest.mark.parametrize("op", ["register_graphics_kernel", "register_compute_kernel"])
def test_a_kernel_build_queued_behind_others_is_not_timed_out_while_they_are_built(
    stand_in_parent, op
):
    """The app process builds a helper's kernels one at a time, so the last of
    many asked for at once is answered long after it was sent.

    Fail-without-fix: each build's wait is counted from when it was sent, so
    every one answered past the timeout is refused, though none took as long.
    """
    timeout_seconds = 1.0
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    sent_at = time.monotonic()
    builds = []
    request_ids = []
    for _ in range(5):
        builds.append(ask_on_a_thread(bridge, op, timeout_seconds))
        request_ids.append(stand_in_parent.receive()["request_id"])

    for request_id in request_ids:
        time.sleep(0.4)
        stand_in_parent.send(
            {"rpc": "escalate_response", "request_id": request_id, "result": "ok"}
        )

    for asking, ended_with in builds:
        asking.join(timeout=5.0)
        (answer,) = ended_with
        assert isinstance(answer, dict), answer
    assert time.monotonic() - sent_at > timeout_seconds, "the last was answered past its timeout"


def test_a_kernel_build_nobody_answers_still_times_out(stand_in_parent):
    """A build waits its whole timeout from the last build answered, and no
    longer; and an answer to anything else gives it no more time."""
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    answered, answered_with = ask_on_a_thread(bridge, "register_graphics_kernel", 0.5)
    first = stand_in_parent.receive()["request_id"]
    never_answered, refused_with = ask_on_a_thread(bridge, "register_graphics_kernel", 0.5)
    stand_in_parent.receive()
    stand_in_parent.send({"rpc": "escalate_response", "request_id": first, "result": "ok"})
    answered.join(timeout=5.0)
    assert isinstance(answered_with[0], dict)

    other, _ = ask_on_a_thread(bridge, "acquire_texture", 5.0)
    other_id = stand_in_parent.receive()["request_id"]
    time.sleep(0.3)
    stand_in_parent.send({"rpc": "escalate_response", "request_id": other_id, "result": "ok"})
    other.join(timeout=5.0)
    answered_other_at = time.monotonic()

    never_answered.join(timeout=5.0)
    assert isinstance(refused_with[0], node_interpreter_bootstrap.EscalateRequestError)
    assert time.monotonic() - answered_other_at < 0.45, "the other answer gave it more time"


def test_a_late_refusal_created_nothing_so_nothing_is_released(stand_in_parent):
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    with pytest.raises(node_interpreter_bootstrap.EscalateRequestError):
        bridge.request_from_parent({"op": "acquire_pixel_buffer"}, timeout_seconds=0.1)
    request = stand_in_parent.receive()

    stand_in_parent.send(
        {
            "rpc": "escalate_response",
            "request_id": request["request_id"],
            "result": "err",
            "message": "the pool is at its cap",
        }
    )

    assert stand_in_parent.receive(timeout_seconds=0.5) is None


def test_an_answer_delivered_before_the_channel_closes_is_still_its_callers(
    stand_in_parent,
):
    """An answer already in its slot belongs to its caller even when the
    channel closes before the caller reads it; otherwise what the answer
    created is neither handed back nor released."""
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    slot = node_interpreter_bootstrap._PendingEscalateResponse()
    bridge._pending_escalate_responses["r-delivered"] = slot
    answer = {
        "rpc": "escalate_response",
        "request_id": "r-delivered",
        "result": "ok",
        "handle_id": "created-before-the-close",
    }

    assert bridge._deliver_escalate_response(answer)
    bridge._wake_every_pending_escalate_caller()

    assert slot.arrived.is_set()
    assert slot.message == answer


def test_a_request_waited_on_with_no_deadline_takes_an_answer_however_late(stand_in_parent):
    """An answer arriving after the bridge's bound on an escalate still reaches a caller that
    asked with no deadline, scaled here to a bound of a tenth of a second.

    Fail-without-fix: treat `None` as the default bound and the caller gives up before the
    parent answers.
    """
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    answers = []
    asking = threading.Thread(
        target=lambda: answers.append(
            bridge.request_from_parent({"op": "register_graphics_kernel"}, timeout_seconds=None)
        )
    )
    asking.start()
    request = stand_in_parent.receive()
    asking.join(timeout=0.3)
    assert asking.is_alive(), "the caller stopped waiting with no deadline set"

    stand_in_parent.send(
        {
            "rpc": "escalate_response",
            "request_id": request["request_id"],
            "result": "ok",
            "handle_id": "built-late",
        }
    )
    asking.join(timeout=5.0)
    assert answers and answers[0]["handle_id"] == "built-late", answers


def test_a_wait_for_an_answer_is_told_with_its_request_and_whether_it_was_refused(
    stand_in_parent, monkeypatch
):
    """Fail-without-fix: a recording shows nothing of what a node waits for the engine to do."""
    told = []
    monkeypatch.setattr(parent_process_bridge, "begin_to_wait_for_the_engine", lambda op: op)
    monkeypatch.setattr(
        parent_process_bridge, "finish_waiting_for_the_engine", lambda *wait: told.append(wait)
    )
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    for result in ("ok", "err"):
        asking = ask_on_a_thread(bridge, "wait_device_idle", 5.0)
        request = stand_in_parent.receive()
        stand_in_parent.send(
            {
                "rpc": "escalate_response",
                "request_id": request["request_id"],
                "result": result,
                "message": "",
            }
        )
        asking[0].join(timeout=5.0)
        op, request_id, byte_count, raised = told.pop()
        assert (op, request_id, raised) == (
            "wait_device_idle",
            request["request_id"],
            result == "err",
        )
        assert byte_count > len(request_id)


def test_a_request_waited_on_with_no_deadline_fails_once_the_channel_closes(stand_in_parent):
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    failures = []

    def ask() -> None:
        try:
            bridge.request_from_parent({"op": "register_graphics_kernel"}, timeout_seconds=None)
        except node_interpreter_bootstrap.EscalateRequestError as failure:
            failures.append(failure)

    asking = threading.Thread(target=ask)
    asking.start()
    assert stand_in_parent.receive() is not None
    stand_in_parent.close()
    asking.join(timeout=5.0)
    assert not asking.is_alive(), "a closed channel left the caller waiting"
    assert failures and "closed" in str(failures[0]), failures


def test_a_frame_the_helper_cannot_read_fails_a_request_waited_on_with_no_deadline(
    stand_in_parent,
):
    """Fail-without-fix: the reader dies on the frame it cannot decode without
    waking anyone, so a caller with no deadline waits forever."""
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    failures = []

    def ask() -> None:
        try:
            bridge.request_from_parent({"op": "register_graphics_kernel"}, timeout_seconds=None)
        except node_interpreter_bootstrap.EscalateRequestError as failure:
            failures.append(failure)

    asking = threading.Thread(target=ask)
    asking.start()
    assert stand_in_parent.receive() is not None
    not_json = b"\xff not a frame"
    stand_in_parent.parent_end.sendall(
        parent_process_bridge.ParentProcessBridge._FRAME_LENGTH_PREFIX.pack(len(not_json))
        + not_json
    )
    asking.join(timeout=5.0)
    assert not asking.is_alive(), "an unreadable frame left the caller waiting"
    assert failures, "the caller was not told the channel ended"
    assert bridge.next_lifecycle_command() is None


def receive_answering_how_its_builds_stand(stand_in_parent, timeout_seconds: float = 5.0):
    """The next frame that is not a log nor the helper telling how its node's computed values
    build, each of which is answered `ok`; `None` if none arrives inside the deadline."""
    deadline = time.monotonic() + timeout_seconds
    while True:
        frame = stand_in_parent.receive(max(deadline - time.monotonic(), 0.0))
        if frame is None:
            return None
        if frame.get("op") == "set_computed_value_builds":
            stand_in_parent.send(
                {"rpc": "escalate_response", "request_id": frame["request_id"], "result": "ok"}
            )
        elif frame.get("op") != "log":
            return frame


@pytest.mark.missing_on_macos_capability(reason="MoltenVK has no VK_KHR_ray_tracing_pipeline")
def test_teardown_is_answered_only_after_the_releases_its_hook_owed(
    stand_in_parent, monkeypatch
):
    """The parent gives a helper up the moment it answers `teardown`, and a
    release still queued then is never taken. An acceleration structure lives
    on the app process's GPU context rather than on this helper's handles, so
    nothing else ever frees it.

    Fail-without-fix: `done` goes out while the structure's release is still
    queued, so the parent reads it before the release is answered.
    """
    monkeypatch.setenv("STREAMLIB_SURFACE_SOCKET", "/nonexistent/streamlib-surface.sock")
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    lifecycle_thread = drive_lifecycle_on_a_thread(
        bridge, load_node_class(f"{PROBE_MODULE}:ReleasesAStructureInTeardownProbe")
    )

    stand_in_parent.send({"cmd": "setup", "capability": "full", "ports": {}})
    # The structure is built off the frame thread once the body returns, so the setup may be
    # answered before the structure's register asks, and how the build stands is told too.
    register = receive_answering_how_its_builds_stand(stand_in_parent)
    answered_ready_first = register == {"rpc": "ready"}
    if answered_ready_first:
        register = receive_answering_how_its_builds_stand(stand_in_parent)
    assert register is not None, "the structure's register never arrived"
    assert register["op"] == "register_acceleration_structure_blas"
    stand_in_parent.send(
        {
            "rpc": "escalate_response",
            "request_id": register["request_id"],
            "result": "ok",
            "handle_id": "blas-released-in-teardown",
        }
    )
    if not answered_ready_first:
        assert receive_answering_how_its_builds_stand(stand_in_parent) == {"rpc": "ready"}

    stand_in_parent.send({"cmd": "teardown", "capability": "full"})
    release = receive_answering_how_its_builds_stand(stand_in_parent)
    assert release is not None and release.get("op") == "release_handle", (
        f"teardown answered before the structure's release went out: {release}"
    )
    assert release["handle_id"] == "blas-released-in-teardown"
    assert receive_answering_how_its_builds_stand(stand_in_parent, timeout_seconds=0.3) is None, (
        "teardown was answered while its release was still unanswered"
    )
    stand_in_parent.send(
        {
            "rpc": "escalate_response",
            "request_id": release["request_id"],
            "result": "ok",
            "handle_id": "blas-released-in-teardown",
        }
    )
    assert receive_answering_how_its_builds_stand(stand_in_parent) == {"rpc": "done"}
    lifecycle_thread.join(timeout=5.0)
    assert not lifecycle_thread.is_alive()


def test_an_interrupt_during_teardowns_wait_for_releases_still_answers_teardown(
    stand_in_parent, monkeypatch
):
    """The shutdown ladder's interrupt can land while teardown waits for its
    releases to go out; the parent is still owed `done`, or it waits out its
    budget and kills a helper that had finished."""
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()

    def interrupted_while_waiting(timeout_seconds: float) -> bool:
        raise KeyboardInterrupt

    monkeypatch.setattr(
        bridge, "wait_for_every_release_queued_so_far", interrupted_while_waiting
    )
    lifecycle_thread = drive_lifecycle_on_a_thread(
        bridge, load_node_class(f"{PROBE_MODULE}:PassThroughProbe")
    )
    stand_in_parent.send({"cmd": "setup", "capability": "full", "ports": {}})
    assert stand_in_parent.receive() == {"rpc": "ready"}

    stand_in_parent.send({"cmd": "teardown", "capability": "full"})

    assert stand_in_parent.receive() == {"rpc": "done"}
    lifecycle_thread.join(timeout=5.0)
    assert not lifecycle_thread.is_alive()


@pytest.mark.missing_on_macos_capability(reason="MoltenVK has no VK_KHR_ray_tracing_pipeline")
def test_a_release_a_finalizer_owes_on_the_bridge_reader_never_holds_the_reader(
    stand_in_parent, monkeypatch
):
    """The collector runs a cycle's finalizers on whichever thread crossed its
    threshold, and the reader allocates for every frame it decodes, so a GPU
    handle's release can come due on the reader itself.

    Fail-without-fix: the handle's drop waits for its release's answer on the
    reader, the one thread that delivers answers, so every frame behind it —
    the parent's next command included — waits out the escalate timeout.
    """
    monkeypatch.setenv("STREAMLIB_SURFACE_SOCKET", "/nonexistent/streamlib-surface.sock")
    decode_the_frame = parent_process_bridge._decode_frame_payload

    def decode_the_frame_collecting_garbage_on_the_marker(payload: bytes):
        frame = decode_the_frame(payload)
        if frame.get("cmd") == "collect_garbage_on_the_reader":
            gc.collect()
        return frame

    monkeypatch.setattr(
        parent_process_bridge,
        "_decode_frame_payload",
        decode_the_frame_collecting_garbage_on_the_marker,
    )
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    context = _engine.open_runtime_context_full_access_for_helper_process(
        _engine.open_node_link_data_access_for_helper_process(),
        "R-helper-test",
        "P-helper-test",
        bridge.request_from_parent,
        bridge.release_to_parent_without_waiting,
    )

    built_handles: list = []
    builder = threading.Thread(
        target=lambda: built_handles.append(
            context.gpu_full_access.build_triangles_blas(
                [0.0] * 9, [0, 1, 2], label="freed-on-the-reader"
            )
        ),
        name="builds-the-structure",
    )
    builder.start()
    register = stand_in_parent.receive()
    assert register["op"] == "register_acceleration_structure_blas"
    stand_in_parent.send(
        {
            "rpc": "escalate_response",
            "request_id": register["request_id"],
            "result": "ok",
            "handle_id": "blas-freed-on-the-reader",
        }
    )
    builder.join(timeout=5.0)
    assert len(built_handles) == 1, "the structure was never built"

    gc.disable()
    try:
        # Reachable only through a cycle, so only the collector frees it — and
        # the marker below runs the collector on the reader.
        cycle: list = [built_handles.pop()]
        cycle.append(cycle)
        del cycle
        stand_in_parent.send({"cmd": "collect_garbage_on_the_reader"})
        stand_in_parent.send({"cmd": "teardown"})

        release = stand_in_parent.receive()
        assert release is not None, "the freed structure was never released"
        assert release["op"] == "release_handle"
        assert release["handle_id"] == "blas-freed-on-the-reader"
        stand_in_parent.send(
            {
                "rpc": "escalate_response",
                "request_id": release["request_id"],
                "result": "ok",
                "handle_id": "blas-freed-on-the-reader",
            }
        )

        delivered: list = []
        deadline = time.monotonic() + 5.0
        while len(delivered) < 2 and time.monotonic() < deadline:
            was_waiting, command = bridge.next_lifecycle_command_if_waiting()
            if was_waiting:
                delivered.append(command)
            else:
                time.sleep(0.01)
        assert [command["cmd"] for command in delivered] == [
            "collect_garbage_on_the_reader",
            "teardown",
        ], "the reader stalled behind the release a finalizer owed on it"
    finally:
        gc.enable()


@pytest.mark.skipif(
    sys.platform == "win32",
    reason="a Windows helper opens its channel by name, and inherits no descriptor",
)
def test_the_escalate_socket_is_not_inherited_by_anything_the_helper_starts(
    monkeypatch,
):
    """The plan gives a helper's descendants no descriptor of its own. The parent
    cleared `FD_CLOEXEC` on this fd to hand it over, and `socket.socket(fileno=)`
    leaves the flag exactly as it found it, so an `os.system` or `posix_spawn`
    child would inherit the channel every privileged operation rides.
    """
    parent_end, child_end = socket.socketpair()
    inherited_fd = child_end.detach()
    os.set_inheritable(inherited_fd, True)
    monkeypatch.setenv("STREAMLIB_ESCALATE_FD", str(inherited_fd))

    bridge = ParentProcessBridge.open_the_channel_the_parent_named()
    try:
        assert not os.get_inheritable(inherited_fd)
    finally:
        bridge._parent_channel.close()
        parent_end.close()
