# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A frame the engine drops past its project's budget of frames on the GPU ends the node's call
as a dropped frame: counted, logged once at the start of a run of drops, reported with the processor
time it cost, and never shown as the node raising."""

import time

import pytest

from tatolab.runtime._engine import FrameDroppedAtTheFramesInFlightBudget

pytestmark = pytest.mark.usefixtures("log_records_this_process_sends_its_stand_in_parent")


def test_the_drop_is_a_base_exception_an_except_exception_lets_through():
    assert issubclass(FrameDroppedAtTheFramesInFlightBudget, BaseException)
    assert not issubclass(FrameDroppedAtTheFramesInFlightBudget, Exception)


def test_a_dropped_frame_is_counted_and_never_shown_as_the_node_raising(
    log_records_this_process_sends_its_stand_in_parent,
):
    from tatolab.runtime._hosted_node import HostedNode

    class DropsThenRaisesThenDrops:
        def __init__(self) -> None:
            self.calls = 0
            self.ran_past_the_drop = 0

        def process(self, ctx: object) -> None:
            self.calls += 1
            if self.calls == 3:
                raise RuntimeError("the node's own raise")
            try:
                raise FrameDroppedAtTheFramesInFlightBudget("batch 7 was dropped")
            except Exception:
                pass
            self.ran_past_the_drop += 1

    node_instance = DropsThenRaisesThenDrops()
    hosted = HostedNode(node_instance, None, None)  # type: ignore[arg-type]

    outcomes = [hosted.call_hook("process", None) for _ in range(4)]

    assert outcomes[0] is None and outcomes[1] is None and outcomes[3] is None, (
        "a dropped frame is not the node raising"
    )
    assert outcomes[2] is not None and "the node's own raise" in outcomes[2]
    assert node_instance.ran_past_the_drop == 0, "an `except Exception` lets the drop through"
    assert hosted.frames_dropped_at_the_frames_in_flight_budget == 3
    drops_logged = [
        attrs
        for level, message, attrs in log_records_this_process_sends_its_stand_in_parent
        if "dropped a frame" in message
    ]
    assert [attrs["frames_dropped"] for attrs in drops_logged] == [1, 3], (
        "the first drop of each run of drops is logged, counting every drop so far"
    )


def test_the_processor_time_frames_dropped_cost_is_reported_in_all(monkeypatch: pytest.MonkeyPatch):
    from tatolab.runtime._hosted_node import HostedNode
    from tatolab.sdk import performance

    reported: "list[tuple[str, float]]" = []

    class Sink:
        def report_a_value(self, name: str, value: float) -> None:
            reported.append((name, value))

    monkeypatch.setattr(performance, "_helper_process_sink", Sink())

    class DrawsEveryOther:
        calls = 0

        def process(self, ctx: object) -> None:
            self.calls += 1
            worked_until = time.thread_time_ns() + 2_000_000
            while time.thread_time_ns() < worked_until:
                pass
            if self.calls % 2 == 0:
                raise FrameDroppedAtTheFramesInFlightBudget("the GPU is full")

    hosted = HostedNode(DrawsEveryOther(), None, None)  # type: ignore[arg-type]
    for _ in range(4):
        hosted.call_hook("process", None)

    (_, one), (spent, first), (_, two), (_, both) = reported
    assert [name for name, _ in reported] == ["frames dropped", spent] * 2
    assert (one, two) == (1, 2), "a frame drawn reports nothing"
    assert spent == "processor time of frames dropped ms"
    assert first >= 2 and both >= first + 2
