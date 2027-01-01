# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A world owes the same steps by a moment however it was looked at before, slows with its speed,
and drops what a live project has no time for."""

from __future__ import annotations

import pytest

from tatolab.world.steady_steps import NANOSECONDS_PER_SECOND as SECOND
from tatolab.world.steady_steps import SteadySteps


def taken_by(steps: SteadySteps, looks: "list[int]", speed: float = 1.0) -> int:
    for now_ns in looks:
        steps.taken += steps.due(now_ns, speed, at_most_caught_up=False)
    return steps.taken


@pytest.mark.parametrize("speed", [1.0, 0.3, 2.5])
def test_the_same_steps_are_taken_by_a_moment_whatever_looks_came_before_it(speed: float):
    at_60 = taken_by(SteadySteps(120, 7, speed), [7 + each * SECOND // 60 for each in range(601)], speed)
    at_24 = taken_by(SteadySteps(120, 7, speed), [7 + each * SECOND // 24 for each in range(241)], speed)
    uneven = taken_by(SteadySteps(120, 7, speed), [7, 9, 3 * SECOND + 1, 3 * SECOND + 2, 7 + 10 * SECOND], speed)
    assert at_60 == at_24 == uneven == int(1200 * speed)


def test_a_paused_world_owes_no_steps_and_goes_on_from_where_it_was():
    steps = SteadySteps(100, 0, 1.0)
    taken_by(steps, [SECOND])
    taken_by(steps, [2 * SECOND, 60 * SECOND], speed=0.0)
    assert steps.taken == 100
    assert taken_by(steps, [61 * SECOND]) == 200


def test_time_that_goes_back_owes_no_steps_and_then_goes_on():
    steps = SteadySteps(100, 0, 1.0)
    assert taken_by(steps, [5 * SECOND, 2 * SECOND]) == 500
    assert taken_by(steps, [3 * SECOND]) == 600


def test_a_live_project_catches_up_a_tenth_of_a_second_and_drops_the_rest():
    steps = SteadySteps(120, 0, 1.0)
    steps.taken += steps.due(5 * SECOND, 1.0, at_most_caught_up=True)
    assert steps.taken == 12
    steps.taken += steps.due(5 * SECOND + SECOND // 20, 1.0, at_most_caught_up=True)
    assert steps.taken == 18


def test_each_step_falls_at_the_project_time_it_stands_for():
    steps = SteadySteps(100, 500, 2.0)
    steps.due(500 + SECOND, 2.0, at_most_caught_up=False)
    assert [steps.project_time_of(step) for step in (1, 2, 200)] == [
        500 + SECOND // 200, 500 + SECOND // 100, 500 + SECOND,
    ]


def test_the_picture_is_drawn_as_far_into_the_next_step_as_the_worlds_time_is():
    steps = SteadySteps(10, 0, 1.0)
    taken_by(steps, [SECOND + SECOND // 40])
    assert steps.taken == 10
    assert steps.fraction_of_the_next == pytest.approx(0.25)
