# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a helper lets go of when a node's `process()` raises: the frames the call read, and
nothing the node still uses."""

import gc
import time
from collections.abc import Iterator

import pytest

from helper_process_test_support import PROBE_MODULE, drive_lifecycle_on_a_thread
from tatolab.runtime._node_interpreter_bootstrap import (
    ParentProcessBridge,
    load_node_class,
)

pytestmark = pytest.mark.usefixtures(
    "private_iceoryx2_domain_for_this_test_process",
    "log_records_this_process_sends_its_stand_in_parent",
)


def test_a_process_that_raises_lets_go_of_each_frame_it_read(stand_in_parent):
    """A frame a raising `process()` read is let go as the call ends, not held until Python
    next collects its oldest objects: a held frame keeps its pool slot, and once the producer's
    whole pool is held it stops, so nothing allocates enough to ever start that collection.

    Fail-without-fix: the raise's traceback keeps the call's frames, the frame of the loop that
    called `process()` holds the raise, and that cycle keeps every frame read.
    """
    from helper_process_probes import FRAMES_THE_RAISING_PROBE_READ

    FRAMES_THE_RAISING_PROBE_READ.clear()
    collecting_was_enabled = gc.isenabled()
    gc.disable()
    try:
        bridge = ParentProcessBridge(stand_in_parent.child_end)
        bridge.start_reading()
        lifecycle_thread = drive_lifecycle_on_a_thread(
            bridge, load_node_class(f"{PROBE_MODULE}:RaisesHoldingAFrameItReadProbe")
        )
        stand_in_parent.send({"cmd": "setup", "capability": "full", "ports": {}})
        assert stand_in_parent.receive() == {"rpc": "ready"}
        stand_in_parent.send({"cmd": "run", "execution": "continuous", "interval_ms": 5})

        while True:
            frame = stand_in_parent.receive()
            assert frame is not None, "the helper sent the parent nothing"
            if frame.get("op") == "set_process_raising_because":
                stand_in_parent.send(
                    {"rpc": "escalate_response", "request_id": frame["request_id"], "result": "ok"}
                )
                break

        deadline = time.monotonic() + 5.0
        while len(FRAMES_THE_RAISING_PROBE_READ) < 6:
            assert time.monotonic() < deadline, "process() stopped being called"
            time.sleep(0.01)

        stand_in_parent.send({"cmd": "stop", "capability": "full"})
        stand_in_parent.send({"cmd": "teardown", "capability": "full"})
        answers = []
        while len(answers) < 2:
            frame = stand_in_parent.receive()
            assert frame is not None, "the helper sent the parent nothing"
            if frame.get("op") != "log":
                answers.append(frame["rpc"])
        assert answers == ["stopped", "done"]
        lifecycle_thread.join(timeout=5.0)
        assert not lifecycle_thread.is_alive()

        frames_still_held = [read for read in FRAMES_THE_RAISING_PROBE_READ if read() is not None]
        assert frames_still_held == [], (
            f"{len(frames_still_held)} of the {len(FRAMES_THE_RAISING_PROBE_READ)} frames the "
            f"raising process() read are still held"
        )
    finally:
        if collecting_was_enabled:
            gc.enable()
        FRAMES_THE_RAISING_PROBE_READ.clear()


def test_letting_go_of_a_raise_leaves_a_generator_the_node_still_runs():
    """A raise chained to one a node's generator caught keeps that generator running: clearing
    a suspended generator's frame would close it under the node."""
    from tatolab.runtime._hosted_node import HostedNode

    def caught_and_kept() -> Iterator[BaseException]:
        try:
            raise ValueError("caught inside the generator")
        except ValueError as caught:
            while True:
                yield caught

    class RaisesFromWhatItsGeneratorCaught:
        def __init__(self) -> None:
            self.kept = caught_and_kept()

        def process(self, ctx: object) -> None:
            raise RuntimeError("raised from what the generator caught") from next(self.kept)

    node_instance = RaisesFromWhatItsGeneratorCaught()
    hosted = HostedNode(node_instance, None, None)  # type: ignore[arg-type]

    raised = hosted.call_hook("process", None)

    assert isinstance(raised, RuntimeError)
    assert isinstance(next(node_instance.kept), ValueError)
