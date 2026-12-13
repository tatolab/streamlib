# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` functions `test_project_clock.py` runs from the suite project."""

from project_clock_of_a_suite_comp import (
    runs_on_the_project_clock,
    scaled_project_clock,
    stepped_project_clock,
)
from tatolab.sdk import CompBuilder, graph_generator

from project_clock_nodes import (
    CROSSING_TICK_COUNTER_INTERVAL_MS,
    STEPPED_PROJECT_STEP_MS,
    STEPPED_PROJECT_STEPS,
    ContinuousTickCounterSource,
    LastStepReporterSink,
    RealTimePacedReporterSink,
    RealTimeCrossingTickCounterSource,
    RealTimePacedWriterSource,
    RelayWhoseFirstHelperDiesMidStep,
    SlowStepRelay,
    StepTimeReporterSink,
    StepTimeWriterSource,
    ProjectTimeStampReporterSink,
    ProjectTimeWriterSource,
    TwoWritesPerStepSource,
)

#: The scale the slow-motion project runs at.
SLOW_MOTION_SCALE = 0.5

#: The scale above real time the fast-forward project runs at.
FAST_FORWARD_SCALE = 4.0


def _writer_into_reporter(comp_builder: CompBuilder) -> None:
    writer = comp_builder.add(ProjectTimeWriterSource)
    reporter = comp_builder.add(ProjectTimeStampReporterSink)
    comp_builder.connect(
        writer.output("stream_times_to_downstream"),
        reporter.input("stream_times_from_upstream"),
    )


@runs_on_the_project_clock(scaled_project_clock(scale=SLOW_MOTION_SCALE))
@graph_generator
def project_times_in_slow_motion(comp_builder: CompBuilder) -> None:
    """A project-time writer into a stamp reporter, at half real time."""
    _writer_into_reporter(comp_builder)


@graph_generator
def project_times_in_real_time(comp_builder: CompBuilder) -> None:
    """A project-time writer into a stamp reporter, on the machine clock."""
    _writer_into_reporter(comp_builder)


@runs_on_the_project_clock(scaled_project_clock(scale=SLOW_MOTION_SCALE))
@graph_generator
def continuous_ticks_in_slow_motion(comp_builder: CompBuilder) -> None:
    """A continuous tick counter alone, at half real time until the test rescales it."""
    comp_builder.add(ContinuousTickCounterSource)


@runs_on_the_project_clock(
    scaled_project_clock(
        scale=SLOW_MOTION_SCALE,
        step_ns=CROSSING_TICK_COUNTER_INTERVAL_MS * 1_000_000,
    )
)
@graph_generator
def continuous_ticks_crossing_real_time(comp_builder: CompBuilder) -> None:
    """A continuous tick counter alone, at half real time in steps of its interval
    until the test rescales it across 1× and back."""
    comp_builder.add(RealTimeCrossingTickCounterSource)


def _step_writer_through_a_slow_relay_into_a_reporter(comp_builder: CompBuilder) -> None:
    writer = comp_builder.add(StepTimeWriterSource)
    relay = comp_builder.add(SlowStepRelay)
    reporter = comp_builder.add(StepTimeReporterSink)
    comp_builder.connect(
        writer.output("step_times_to_downstream"),
        relay.input("step_times_from_upstream"),
    )
    comp_builder.connect(
        relay.output("step_times_to_downstream"),
        reporter.input("step_times_from_upstream"),
    )


@runs_on_the_project_clock(
    stepped_project_clock(
        step_ns=STEPPED_PROJECT_STEP_MS * 1_000_000,
        stop_after_steps=STEPPED_PROJECT_STEPS,
    )
)
@graph_generator
def step_times_through_a_slow_relay(comp_builder: CompBuilder) -> None:
    """A step-time writer through a slow relay into a reporter, on an unpaced stepped clock."""
    _step_writer_through_a_slow_relay_into_a_reporter(comp_builder)


@runs_on_the_project_clock(
    scaled_project_clock(
        scale=FAST_FORWARD_SCALE,
        step_ns=STEPPED_PROJECT_STEP_MS * 1_000_000,
    )
)
@graph_generator
def step_times_through_a_slow_relay_in_fast_forward(comp_builder: CompBuilder) -> None:
    """A step-time writer through a slow relay into a reporter, on a clock scaled above 1×."""
    _step_writer_through_a_slow_relay_into_a_reporter(comp_builder)


@runs_on_the_project_clock(stepped_project_clock(step_ns=STEPPED_PROJECT_STEP_MS * 1_000_000))
@graph_generator
def real_time_writes_beside_steps(comp_builder: CompBuilder) -> None:
    """A node paced by real time into a reporter, beside the step chain, on an unpaced stepped clock."""
    _step_writer_through_a_slow_relay_into_a_reporter(comp_builder)
    real_time_writer = comp_builder.add(RealTimePacedWriterSource)
    real_time_reporter = comp_builder.add(RealTimePacedReporterSink)
    comp_builder.connect(
        real_time_writer.output("real_time_writes_to_downstream"),
        real_time_reporter.input("real_time_writes_from_upstream"),
    )


@runs_on_the_project_clock(
    stepped_project_clock(
        step_ns=STEPPED_PROJECT_STEP_MS * 1_000_000,
        stop_after_steps=STEPPED_PROJECT_STEPS,
    )
)
@graph_generator
def two_writes_per_step_through_a_relay_whose_helper_dies(comp_builder: CompBuilder) -> None:
    """Two writes a step through a relay whose first helper dies with one unread, on an unpaced stepped clock."""
    writer = comp_builder.add(TwoWritesPerStepSource)
    relay = comp_builder.add(RelayWhoseFirstHelperDiesMidStep)
    reporter = comp_builder.add(LastStepReporterSink)
    comp_builder.connect(
        writer.output("step_indices_to_downstream"),
        relay.input("step_indices_from_upstream"),
    )
    comp_builder.connect(
        relay.output("step_indices_to_downstream"),
        reporter.input("step_indices_from_upstream"),
    )
