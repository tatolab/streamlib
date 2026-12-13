# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The `@graph_generator` functions `test_helper_shutdown_ladder.py` runs from the suite project."""

from tatolab.sdk import CompBuilder, graph_generator

from interpreter_lifecycle_nodes import (
    AsleepInItsCallbackAndSlowToTearDownProbe,
    AsleepInItsCallbackProbe,
    AsleepInItsCallbackRecordingItsTeardownProbe,
    StartsAProcessThatOutlivesItProbe,
    ThirtySecondImportProbe,
    WorkerKeepingTeardownGoingProbe,
)


@graph_generator
def one_node_asleep_in_its_callback(comp_builder: CompBuilder) -> None:
    """One node that sleeps in `process()`."""
    comp_builder.add(AsleepInItsCallbackProbe)


@graph_generator
def two_nodes_asleep_recording_their_teardown(comp_builder: CompBuilder) -> None:
    """Two nodes asleep in `process()`, each recording its own teardown."""
    for _ in range(2):
        comp_builder.add(AsleepInItsCallbackRecordingItsTeardownProbe)


@graph_generator
def three_nodes_slow_to_tear_down(comp_builder: CompBuilder) -> None:
    """Three nodes asleep in `process()`, each three seconds over its teardown."""
    for _ in range(3):
        comp_builder.add(AsleepInItsCallbackAndSlowToTearDownProbe)


@graph_generator
def a_teardown_only_a_forced_shutdown_cuts_short(comp_builder: CompBuilder) -> None:
    """One node with a thirty-second teardown and a forked worker ignoring SIGTERM."""
    comp_builder.add(WorkerKeepingTeardownGoingProbe)


@graph_generator
def a_process_the_project_started_outlives_it(comp_builder: CompBuilder) -> None:
    """One node that starts a process outliving `tatolabd`, holding every descriptor it can."""
    comp_builder.add(StartsAProcessThatOutlivesItProbe)


@graph_generator
def a_helper_still_importing(comp_builder: CompBuilder) -> None:
    """One node whose module takes thirty seconds to import in its helper."""
    comp_builder.add(ThirtySecondImportProbe)
