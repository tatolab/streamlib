# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A call the parent asks of a node function between its frames, such as an edit of its
contents, reads the node's inputs as a frame does, each value written before it taken."""

from __future__ import annotations

import time
from typing import Any, Callable

import pytest

from tatolab.runtime._node_function_running import NodeFunctionNotRunningAFrame, NodeFunctionRunning
from tatolab.stream import Input, computed, node

# The function `ReadsItsGainWhenAsked` names to read its gain outside its frames.
READ_THE_GAIN: "list[Callable[[], float]]" = []


@node(execution="continuous", interval_ms=5)
def ReadsItsGainWhenAsked(*, gain: Input[float] = Input(1.0)) -> Any:
    """Names a function that reads its gain, as an editor would."""
    doubled = computed(lambda: gain.get() * 2)
    READ_THE_GAIN[:] = [gain.get]

    def each_frame(ctx: Any) -> None:
        doubled.get()

    return each_frame


def a_running_node(*, starts_building: bool = True) -> NodeFunctionRunning:
    running = NodeFunctionRunning(
        ReadsItsGainWhenAsked,
        values_to_build_with={"gain": 2.0},
        pins={},
        bind_pins=lambda members: {},
        slot_counts={},
        starts_building_at_its_setup=starts_building,
    )
    running.setup(None)
    return running


def called_once_built(running: NodeFunctionRunning, call: "Callable[[], Any]") -> Any:
    deadline = time.monotonic() + 5.0
    while True:
        try:
            return running.call_as_a_frame(call)
        except NodeFunctionNotRunningAFrame:
            if time.monotonic() > deadline:
                raise
            time.sleep(0.01)


def test_a_call_between_frames_reads_each_input_as_last_written():
    running = a_running_node()

    first = called_once_built(running, READ_THE_GAIN[0])
    running.write_inputs({"gain": 5.0})
    after_a_write = running.call_as_a_frame(READ_THE_GAIN[0])
    running.stop(None)

    assert (first, after_a_write) == (2.0, 5.0)
    with pytest.raises(RuntimeError, match="reads only in a build or a frame"):
        READ_THE_GAIN[0]()


def test_what_the_call_raises_reaches_its_caller():
    running = a_running_node()
    called_once_built(running, lambda: None)

    def refuses() -> None:
        raise ValueError("no prim at /World/Sofa")

    with pytest.raises(ValueError, match="no prim at /World/Sofa"):
        running.call_as_a_frame(refuses)
    running.stop(None)


def test_a_call_before_the_node_runs_a_frame_is_refused_saying_so():
    running = a_running_node(starts_building=False)

    with pytest.raises(NodeFunctionNotRunningAFrame, match="runs no frame yet"):
        running.call_as_a_frame(READ_THE_GAIN[0])
    running.stop(None)
