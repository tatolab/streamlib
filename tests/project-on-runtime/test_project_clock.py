# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A comp's clock, as helper-placed nodes read it and their writes are stamped on it.

The writer and the reporter each run in their own helper process, so the
project time they agree on reached both through the project's clock board.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from conftest import TatolabdUnderTest
from engine_media_clock import engine_media_clock_now_ns
from project_clock_nodes import (
    CONTINUOUS_TICK_COUNTER_INTERVAL_MS,
    CROSSING_TICK_COUNTER_INTERVAL_MS,
    REAL_TIME_PACED_MESSAGES_REPORTED,
    REAL_TIME_PACED_WRITER_INTERVAL_MS,
    STEP_THE_RELAY_HELPER_DIES_IN,
    STEPPED_PROJECT_STEP_MS,
    STEPPED_PROJECT_STEPS,
)
from project_clock_projects import (
    FAST_FORWARD_SCALE,
    SLOW_MOTION_SCALE,
    continuous_ticks_crossing_real_time,
    continuous_ticks_in_slow_motion,
    real_time_writes_beside_steps,
    step_times_through_a_slow_relay,
    step_times_through_a_slow_relay_in_fast_forward,
    two_writes_per_step_through_a_relay_whose_helper_dies,
    project_times_in_real_time,
    project_times_in_slow_motion,
)

pytestmark = [pytest.mark.requires_gpu]

REPORT_TIMEOUT_SECONDS = 30.0

#: How far a measured rate may stray from the clock's scale: the writer's two
#: reads of the two clocks are a few microseconds apart over half a second.
RATE_TOLERANCE = 0.02

#: How far, in project nanoseconds, the reader's clock may run ahead of a stamp:
#: one second of delivery at half speed.
READER_AHEAD_OF_STAMP_BOUND_NS = 500_000_000


def the_stamps_reported_by(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
    project_function: Any,
) -> "dict[str, dict[str, Any]]":
    tatolabd = start_tatolabd_running_project(project_function)
    reported = tatolabd.await_marker("PROJECT_TIME_STAMPS", timeout=REPORT_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    return reported


def project_seconds_per_machine_second(first: "dict[str, Any]", last: "dict[str, Any]") -> float:
    return (last["written_project_time_ns"] - first["written_project_time_ns"]) / (
        last["written_machine_time_ns"] - first["written_machine_time_ns"]
    )


def test_a_slow_motion_projects_nodes_read_and_stamp_half_real_time(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    reported = the_stamps_reported_by(start_tatolabd_running_project, project_times_in_slow_motion)
    first, last = reported["first"], reported["last"]

    for seen in (first, last):
        assert seen["writer_mode"] == "scaled" and seen["reader_mode"] == "scaled", seen
        assert seen["writer_scale"] == SLOW_MOTION_SCALE, seen
        assert seen["written_project_time_ns"] <= seen["stamp_ns"] <= seen["reader_stream_time_ns"], (
            f"a write with no stamp is stamped with project time between the writer's read and "
            f"the reader's: {seen}"
        )
        assert seen["reader_stream_time_ns"] - seen["stamp_ns"] < READER_AHEAD_OF_STAMP_BOUND_NS, (
            f"the reader's project time runs no further ahead of the stamp than delivery takes: {seen}"
        )

    rate = project_seconds_per_machine_second(first, last)
    assert abs(rate - SLOW_MOTION_SCALE) < RATE_TOLERANCE, (
        f"project time advanced {rate:.3f} s per machine second, not {SLOW_MOTION_SCALE}"
    )
    stamp_rate = (last["stamp_ns"] - first["stamp_ns"]) / (
        last["written_machine_time_ns"] - first["written_machine_time_ns"]
    )
    assert abs(stamp_rate - SLOW_MOTION_SCALE) < RATE_TOLERANCE * 5, (
        f"stamps advanced {stamp_rate:.3f} s per machine second, not {SLOW_MOTION_SCALE}"
    )


def test_a_real_time_projects_nodes_read_and_stamp_the_machine_clock(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    before = engine_media_clock_now_ns()
    reported = the_stamps_reported_by(start_tatolabd_running_project, project_times_in_real_time)
    after = engine_media_clock_now_ns()

    for seen in (reported["first"], reported["last"]):
        assert seen["writer_mode"] == "real" and seen["reader_mode"] == "real", seen
        assert seen["writer_scale"] == 1.0, seen
        assert before <= seen["written_project_time_ns"] <= seen["stamp_ns"] <= after, seen
        assert seen["written_project_time_ns"] <= seen["written_machine_time_ns"], seen


#: The scale the test warps the slow-motion project to while it runs.
LIVE_RESCALED_SCALE = 0.25

#: How far a tick's mean machine interval may stray from the one its scale names.
TICK_INTERVAL_TOLERANCE = 0.25


def assert_ticks_paced_on_project_time(
    reported: "dict[str, Any]",
    scale: float,
    interval_ms: int = CONTINUOUS_TICK_COUNTER_INTERVAL_MS,
) -> None:
    assert reported["scale"] == scale, reported
    interval_ns = interval_ms * 1_000_000
    project_interval_ns = reported["project_elapsed_ns"] / reported["ticks"]
    machine_interval_ns = reported["machine_elapsed_ns"] / reported["ticks"]
    assert abs(project_interval_ns / interval_ns - 1) < TICK_INTERVAL_TOLERANCE, (
        f"at {scale}× a tick took {project_interval_ns / 1e6:.2f} project ms, not "
        f"{interval_ms}: {reported}"
    )
    assert abs(machine_interval_ns * scale / interval_ns - 1) < TICK_INTERVAL_TOLERANCE, (
        f"at {scale}× a tick took {machine_interval_ns / 1e6:.2f} machine ms, not "
        f"{interval_ms / scale}: {reported}"
    )


def test_a_continuous_node_fires_on_project_time_and_follows_a_live_rescale(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(continuous_ticks_in_slow_motion)
    project_id = tatolabd.await_the_latest_project_loaded()

    at_the_declared_scale = tatolabd.await_marker(
        "CONTINUOUS_TICKS_AT_SCALE_0", timeout=REPORT_TIMEOUT_SECONDS
    )
    rescaled = tatolabd.local_api_client().call_tool(
        "set_project_clock_scale", {"project_id": project_id, "scale": LIVE_RESCALED_SCALE}
    )
    at_the_live_scale = tatolabd.await_marker(
        "CONTINUOUS_TICKS_AT_SCALE_1", timeout=REPORT_TIMEOUT_SECONDS
    )
    graph = tatolabd.local_api_client().graph(project_id)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert rescaled == {"project_id": project_id, "scale": LIVE_RESCALED_SCALE}
    assert_ticks_paced_on_project_time(at_the_declared_scale, SLOW_MOTION_SCALE)
    assert_ticks_paced_on_project_time(at_the_live_scale, LIVE_RESCALED_SCALE)
    assert at_the_live_scale["project_time_went_backwards"] is False, at_the_live_scale
    assert graph["clock"]["scale"] == SLOW_MOTION_SCALE, graph


def test_a_real_time_projects_clock_is_not_rescaled(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(project_times_in_real_time)
    project_id = tatolabd.await_the_latest_project_loaded()

    refusal = tatolabd.local_api_client().call_tool_refusal(
        "set_project_clock_scale", {"project_id": project_id, "scale": 0.5}
    )
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert f"`{project_id}` runs on a real clock" in refusal, refusal


def test_a_stepped_project_runs_each_step_through_helpers_faster_than_real_time(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(step_times_through_a_slow_relay)
    reported = tatolabd.await_marker("STEPPED_PROJECT_RUN", timeout=REPORT_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    seen = reported["seen"]
    step_ns = STEPPED_PROJECT_STEP_MS * 1_000_000
    base_ns = seen[0]["written_project_time_ns"] - seen[0]["step_index"] * step_ns
    assert [message["step_index"] for message in seen] == list(range(STEPPED_PROJECT_STEPS)), seen
    for message in seen:
        step_time_ns = base_ns + message["step_index"] * step_ns
        assert message["written_project_time_ns"] == step_time_ns, message
        assert message["stamp_the_relay_read_ns"] == step_time_ns, message
        assert message["relay_project_time_ns"] == step_time_ns, (
            f"the step stays open while the slow relay holds its message: {message}"
        )
        assert message["stamp_ns"] == step_time_ns, message
        assert message["reader_step_index"] == message["step_index"], message
        assert message["lost_since_last_read"] == 0, message
    project_elapsed_ns = STEPPED_PROJECT_STEPS * step_ns
    assert reported["machine_elapsed_ns"] < project_elapsed_ns / 2, (
        f"{STEPPED_PROJECT_STEPS} unpaced steps of {STEPPED_PROJECT_STEP_MS} ms took "
        f"{reported['machine_elapsed_ns'] / 1e6:.0f} machine ms"
    )


def test_a_project_scaled_above_real_time_runs_each_step_through_helpers_paced_at_its_scale(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(step_times_through_a_slow_relay_in_fast_forward)
    reported = tatolabd.await_marker("STEPPED_PROJECT_RUN", timeout=REPORT_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    seen = reported["seen"]
    step_ns = STEPPED_PROJECT_STEP_MS * 1_000_000
    base_ns = seen[0]["written_project_time_ns"] - seen[0]["step_index"] * step_ns
    assert [message["step_index"] for message in seen] == list(range(STEPPED_PROJECT_STEPS)), seen
    for message in seen:
        step_time_ns = base_ns + message["step_index"] * step_ns
        assert message["written_project_time_ns"] == step_time_ns, message
        assert message["relay_project_time_ns"] == step_time_ns, (
            f"the step stays open while the slow relay holds its message: {message}"
        )
        assert message["stamp_ns"] == step_time_ns, message
        assert message["lost_since_last_read"] == 0, message
    paced_ns = (STEPPED_PROJECT_STEPS - 1) * step_ns / FAST_FORWARD_SCALE
    real_time_ns = STEPPED_PROJECT_STEPS * step_ns
    assert paced_ns <= reported["machine_elapsed_ns"] < real_time_ns, (
        f"{STEPPED_PROJECT_STEPS} steps of {STEPPED_PROJECT_STEP_MS} ms at {FAST_FORWARD_SCALE}× took "
        f"{reported['machine_elapsed_ns'] / 1e6:.0f} machine ms"
    )


def test_a_live_rescale_across_real_time_moves_a_helpers_continuous_node_into_steps_and_out(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(continuous_ticks_crossing_real_time)
    project_id = tatolabd.await_the_latest_project_loaded()

    below_real_time = tatolabd.await_marker(
        "CONTINUOUS_TICKS_AT_SCALE_0", timeout=REPORT_TIMEOUT_SECONDS
    )
    into_steps = tatolabd.local_api_client().call_tool(
        "set_project_clock_scale", {"project_id": project_id, "scale": FAST_FORWARD_SCALE}
    )
    in_steps = tatolabd.await_marker("CONTINUOUS_TICKS_AT_SCALE_1", timeout=REPORT_TIMEOUT_SECONDS)
    out_of_steps = tatolabd.local_api_client().call_tool(
        "set_project_clock_scale", {"project_id": project_id, "scale": SLOW_MOTION_SCALE}
    )
    below_again = tatolabd.await_marker(
        "CONTINUOUS_TICKS_AT_SCALE_2", timeout=REPORT_TIMEOUT_SECONDS
    )
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    assert into_steps == {"project_id": project_id, "scale": FAST_FORWARD_SCALE}
    assert out_of_steps == {"project_id": project_id, "scale": SLOW_MOTION_SCALE}
    for reported, scale in (
        (below_real_time, SLOW_MOTION_SCALE),
        (in_steps, FAST_FORWARD_SCALE),
        (below_again, SLOW_MOTION_SCALE),
    ):
        assert_ticks_paced_on_project_time(reported, scale, CROSSING_TICK_COUNTER_INTERVAL_MS)
    assert in_steps["project_elapsed_ns"] == in_steps["ticks"] * CROSSING_TICK_COUNTER_INTERVAL_MS * 1_000_000, (
        f"in steps of its interval, every tick lands one step after the last: {in_steps}"
    )
    assert below_again["project_time_went_backwards"] is False, below_again


def test_a_node_paced_by_real_time_writes_on_the_machine_clock_beside_steps_it_never_holds(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    tatolabd = start_tatolabd_running_project(real_time_writes_beside_steps)
    real_time_writes = tatolabd.await_marker("REAL_TIME_PACED_WRITES", timeout=REPORT_TIMEOUT_SECONDS)
    step_run = tatolabd.await_marker("STEPPED_PROJECT_RUN", timeout=REPORT_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    seen = real_time_writes["seen"]
    assert len(seen) == REAL_TIME_PACED_MESSAGES_REPORTED, seen
    interval_ns = REAL_TIME_PACED_WRITER_INTERVAL_MS * 1_000_000
    for earlier, later in zip(seen, seen[1:]):
        assert later["stamp_ns"] >= later["written_project_time_ns"], (
            f"a write is stamped on project time at the write, no earlier than the writer read it: {later}"
        )
        assert later["stamp_ns"] >= earlier["stamp_ns"], seen
    machine_span_ns = seen[-1]["written_machine_time_ns"] - seen[0]["written_machine_time_ns"]
    assert machine_span_ns >= (len(seen) - 1) * interval_ns * 0.9, (
        f"the node paced by real time wrote over {machine_span_ns / 1e6:.1f} machine ms: {seen}"
    )
    project_span_ns = seen[-1]["stamp_ns"] - seen[0]["stamp_ns"]
    assert project_span_ns > machine_span_ns, (
        f"its writes are stamped on the unpaced stepped project's time, which outruns the machine: "
        f"{project_span_ns / 1e6:.0f} project ms over {machine_span_ns / 1e6:.0f} machine ms"
    )

    step_ns = STEPPED_PROJECT_STEP_MS * 1_000_000
    assert [message["step_index"] for message in step_run["seen"]] == list(
        range(STEPPED_PROJECT_STEPS)
    ), step_run
    assert step_run["machine_elapsed_ns"] < STEPPED_PROJECT_STEPS * step_ns / 2, (
        f"{STEPPED_PROJECT_STEPS} unpaced steps took {step_run['machine_elapsed_ns'] / 1e6:.0f} "
        f"machine ms beside a node paced by real time"
    )


def test_a_helper_that_dies_with_a_message_unread_does_not_hold_its_step_open(
    start_tatolabd_running_project: "Callable[..., TatolabdUnderTest]",
):
    """The relay's first helper takes the first of a step's two messages and
    ends itself; the second dies with it. The engine starts a new helper, and
    the step closes rather than waiting on a message nothing will read."""
    tatolabd = start_tatolabd_running_project(two_writes_per_step_through_a_relay_whose_helper_dies)
    reported = tatolabd.await_marker("STEPS_PAST_A_HELPER_RESTART", timeout=REPORT_TIMEOUT_SECONDS)
    tatolabd.interrupt()
    tatolabd.await_clean_exit()

    seen = reported["step_indices_seen"]
    steps_after_the_restart = range(STEP_THE_RELAY_HELPER_DIES_IN + 1, STEPPED_PROJECT_STEPS)
    for step_index in steps_after_the_restart:
        assert seen.count(step_index) == 2, (
            f"both of step {step_index}'s messages reach the reporter after the restart: {seen}"
        )
