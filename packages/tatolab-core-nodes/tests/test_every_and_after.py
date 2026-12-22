# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Every fires once each time its seconds go by and After once, each on the project's ticks, their bodies run with their inputs and pins."""

from __future__ import annotations

from collections.abc import Iterable
from types import SimpleNamespace
from typing import Any

import pytest

from core_nodes.every_and_after import After, Every

ONE_SECOND_NS = 1_000_000_000

#: The project time of the first tick, which no node may take for the start of time.
FIRST_TICK_AT_NS = 7 * ONE_SECOND_NS


class RecordingOutputPin:
    """An output pin that records each value written, by its stamp."""

    def __init__(self) -> None:
        self.writes: "list[tuple[Any, int | None]]" = []

    def write(self, value: Any, timestamp_ns: "int | None" = None) -> None:
        self.writes.append((value, timestamp_ns))


class HeldInput:
    """A value input holding the value it was last set to."""

    def __init__(self, value: Any) -> None:
        self.value = value

    def get(self) -> Any:
        return self.value


class NodeOnTicks:
    """One node's per-tick function, run on the ticks a test names."""

    def __init__(self, node: Any, **values: Any) -> None:
        self.inputs = {
            member.port: HeldInput(values.get(member.port, member.default))
            for member in node.members
            if member.form == "field"
        }
        self.pins = {
            member.port: RecordingOutputPin() for member in node.members if member.form != "field"
        }
        self.each_tick = node.__wrapped__(**self.inputs, **self.pins)

    def run_at(self, seconds_since_the_first_tick: "Iterable[float]") -> None:
        for seconds in seconds_since_the_first_tick:
            due_at_ns = FIRST_TICK_AT_NS + round(seconds * ONE_SECOND_NS)
            # The run starts late by a while, which must not move a firing.
            self.each_tick(SimpleNamespace(tick=SimpleNamespace(time_ns=due_at_ns), time=due_at_ns + 3_000_000))

    def fired_at(self) -> "list[float]":
        assert all(value is True for value, _stamp in self.pins["fired"].writes)
        return [(stamp - FIRST_TICK_AT_NS) / ONE_SECOND_NS for _value, stamp in self.pins["fired"].writes]

    def skipped(self) -> "list[int]":
        return [value for value, _stamp in self.pins["skipped"].writes]


def ticks_at_60_a_second(count: int) -> "list[float]":
    return [index / 60 for index in range(count)]


def test_every_fires_on_the_tick_its_seconds_go_by_on_and_never_on_the_first():
    every = NodeOnTicks(Every, seconds=2.0)
    every.run_at(ticks_at_60_a_second(60 * 6 + 1))
    assert every.fired_at() == [2.0, 4.0, 6.0]
    assert every.skipped() == [0]


def test_every_fires_within_one_tick_of_a_time_no_tick_falls_on_and_never_drifts():
    every = NodeOnTicks(Every, seconds=0.35)
    every.run_at(ticks_at_60_a_second(60 * 70 + 1))
    fired_at = every.fired_at()
    assert len(fired_at) == 200
    for firing, fired in enumerate(fired_at, start=1):
        assert 0.0 <= fired - 0.35 * firing < 1 / 60


def test_every_fires_on_the_same_steps_of_a_stepped_clock_each_run():
    runs = []
    for _run in range(2):
        every = NodeOnTicks(Every, seconds=2.5)
        every.run_at(range(11))
        runs.append(every.fired_at())
    assert runs == [[3.0, 5.0, 8.0, 10.0]] * 2


def test_every_after_a_stall_fires_once_counts_what_it_missed_and_keeps_its_schedule():
    every = NodeOnTicks(Every, seconds=1.0)
    every.run_at([0.0, 0.5, 1.0, 5.25, 5.5, 6.0])
    assert every.fired_at() == [1.0, 5.25, 6.0]
    assert every.skipped() == [0, 3]


def test_every_shorter_than_the_beat_fires_once_a_tick_and_counts_the_rest():
    every = NodeOnTicks(Every, seconds=0.25)
    every.run_at([0.0, 1.0, 2.0])
    assert every.fired_at() == [1.0, 2.0]
    assert every.skipped() == [0, 3, 6]


def test_a_change_of_seconds_counts_from_the_last_firing():
    every = NodeOnTicks(Every, seconds=2.0)
    every.run_at([0.0, 1.0, 2.0])
    every.inputs["seconds"].value = 0.5
    every.run_at([2.25, 2.5, 3.0])
    assert every.fired_at() == [2.0, 2.5, 3.0]


def test_after_fires_once():
    after = NodeOnTicks(After, seconds=1.5)
    after.run_at(range(8))
    assert after.fired_at() == [2.0]


def test_after_waits_again_from_the_last_tick_reset_was_on_and_never_fires_while_it_is():
    after = NodeOnTicks(After, seconds=2.0)
    after.run_at([0.0, 1.0, 2.0, 3.0])
    after.inputs["reset"].value = True
    after.run_at([4.0, 5.0, 6.0, 7.0])
    after.inputs["reset"].value = False
    after.run_at([8.0, 9.0, 10.0, 11.0])
    assert after.fired_at() == [2.0, 9.0]


@pytest.mark.parametrize("reset", [False, True])
def test_after_no_wait_fires_on_the_first_tick_reset_is_off(reset: bool):
    after = NodeOnTicks(After, seconds=0.0, reset=reset)
    after.run_at([0.0, 1.0])
    assert after.fired_at() == ([] if reset else [0.0])
