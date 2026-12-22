# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Python's full garbage collections run between a node's frames, and cost what was made since
the last rather than everything the node holds."""

import gc
import threading
import time
import weakref
from collections.abc import Iterator
from contextlib import contextmanager

import pytest

from helper_process_probes import (
    CYCLES_THE_CYCLE_MAKING_PROBE_LET_GO_OF,
    THREADS_RUNNING_A_FRAME_OF_THE_CYCLE_MAKING_PROBE,
    CyclesMadeOnAThreadOfItsOwn,
    InACycle,
)
from helper_process_test_support import PROBE_MODULE, drive_lifecycle_on_a_thread
from tatolab.runtime._full_collections_between_frames import FullCollectionsBetweenFrames
from tatolab.runtime._node_interpreter_bootstrap import ParentProcessBridge, load_node_class


@pytest.fixture
def full_collections() -> Iterator[FullCollectionsBetweenFrames]:
    collections = FullCollectionsBetweenFrames()
    collections.start()
    yield collections
    collections.stop()


@contextmanager
def noting_where_each_full_collection_runs(noted: "list[bool]") -> Iterator[None]:
    """Note, as each full collection starts, whether it starts inside a frame."""

    def note(phase: str, info: "dict[str, int]") -> None:
        if phase == "start" and info["generation"] == 2:
            noted.append(
                threading.get_ident() in THREADS_RUNNING_A_FRAME_OF_THE_CYCLE_MAKING_PROBE
            )

    gc.callbacks.append(note)
    try:
        yield
    finally:
        gc.callbacks.remove(note)


def make_objects_until_python_would_collect_everything() -> None:
    while gc.get_count()[2] <= 10:
        made = [[index] for index in range(5_000)]
        made.clear()


@pytest.mark.usefixtures(
    "private_iceoryx2_domain_for_this_test_process",
    "log_records_this_process_sends_its_stand_in_parent",
)
def test_no_full_collection_runs_inside_a_frame(stand_in_parent):
    """A continuous node's full collections all run between its frames, and still collect the
    cycles its frames let go of.

    Fail-without-fix: Python starts each one at the allocation that comes to its threshold, which
    is inside `process()`.
    """
    CYCLES_THE_CYCLE_MAKING_PROBE_LET_GO_OF.clear()
    ran_inside_a_frame: "list[bool]" = []
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    lifecycle_thread = drive_lifecycle_on_a_thread(
        bridge, load_node_class(f"{PROBE_MODULE}:CycleMakingProbe")
    )
    stand_in_parent.send({"cmd": "setup", "capability": "full", "ports": {}})
    assert stand_in_parent.receive() == {"rpc": "ready"}
    with noting_where_each_full_collection_runs(ran_inside_a_frame):
        stand_in_parent.send({"cmd": "run", "execution": "continuous", "interval_ms": 1})
        deadline = time.monotonic() + 20.0
        while len(ran_inside_a_frame) < 6:
            assert time.monotonic() < deadline, "no full collection ran"
            time.sleep(0.01)
        stand_in_parent.send({"cmd": "stop", "capability": "full"})
        stand_in_parent.send({"cmd": "teardown", "capability": "full"})
        assert stand_in_parent.receive()["rpc"] == "stopped"
        assert stand_in_parent.receive()["rpc"] == "done"
    lifecycle_thread.join(timeout=5.0)
    assert not lifecycle_thread.is_alive()

    assert not any(ran_inside_a_frame), (
        f"{sum(ran_inside_a_frame)} of {len(ran_inside_a_frame)} full collections ran inside a frame"
    )
    first_cycle = CYCLES_THE_CYCLE_MAKING_PROBE_LET_GO_OF[0]
    assert first_cycle() is None, "a cycle the first frame let go of was never collected"


@pytest.mark.usefixtures(
    "private_iceoryx2_domain_for_this_test_process",
    "log_records_this_process_sends_its_stand_in_parent",
)
def test_a_node_no_message_reaches_still_has_its_cycles_collected(stand_in_parent):
    """A reactive node nothing is sent to runs no frame, and its full collections still run.

    Fail-without-fix: run them only as `process` returns, and a node whose input stopped keeps
    every cycle a thread of its own lets go of.
    """
    CYCLES_THE_CYCLE_MAKING_PROBE_LET_GO_OF.clear()
    ran_inside_a_frame: "list[bool]" = []
    bridge = ParentProcessBridge(stand_in_parent.child_end)
    bridge.start_reading()
    lifecycle_thread = drive_lifecycle_on_a_thread(
        bridge, load_node_class(f"{PROBE_MODULE}:PassThroughProbe")
    )
    stand_in_parent.send({"cmd": "setup", "capability": "full", "ports": {}})
    assert stand_in_parent.receive() == {"rpc": "ready"}
    with noting_where_each_full_collection_runs(ran_inside_a_frame):
        stand_in_parent.send({"cmd": "run", "execution": "reactive", "interval_ms": 0})
        cycles = CyclesMadeOnAThreadOfItsOwn()
        try:
            deadline = time.monotonic() + 20.0
            # The first is the one the run began with.
            while len(ran_inside_a_frame) < 3:
                assert time.monotonic() < deadline, "no full collection ran while it was idle"
                time.sleep(0.01)
        finally:
            cycles.stop()
        stand_in_parent.send({"cmd": "stop", "capability": "full"})
        stand_in_parent.send({"cmd": "teardown", "capability": "full"})
        assert stand_in_parent.receive()["rpc"] == "stopped"
        assert stand_in_parent.receive()["rpc"] == "done"
    lifecycle_thread.join(timeout=5.0)
    assert not lifecycle_thread.is_alive()


def test_a_collection_scans_none_of_what_the_node_already_held(full_collections):
    """What a full collection found alive is set aside, so the next one doesn't scan it."""
    held = [[index] for index in range(200_000)]
    make_objects_until_python_would_collect_everything()
    full_collections.collect_when_due()

    assert not any(scanned is held for scanned in gc.get_objects())


def test_a_cycle_let_go_of_long_after_it_was_made_is_still_collected(full_collections):
    """A cycle set aside while the node still held it is collected once what the node holds has
    grown by a quarter."""
    cycle = InACycle()
    let_go_of = weakref.ref(cycle)
    make_objects_until_python_would_collect_everything()
    full_collections.collect_when_due()
    del cycle

    held: "list[list[InACycle]]" = []
    for _ in range(200):
        if let_go_of() is None:
            break
        held.append([InACycle() for _ in range(20_000)])
        make_objects_until_python_would_collect_everything()
        full_collections.collect_when_due()

    assert let_go_of() is None, "a cycle set aside was never collected"


def test_nothing_is_collected_before_python_would_have_come_to_it(full_collections):
    gc.collect()
    ran: "list[bool]" = []
    with noting_where_each_full_collection_runs(ran):
        full_collections.collect_when_due()

    assert ran == []


def test_a_node_that_turned_the_collector_off_keeps_it_off():
    was_enabled = gc.isenabled()
    thresholds = gc.get_threshold()
    gc.disable()
    try:
        collections = FullCollectionsBetweenFrames()
        collections.start()
        assert gc.get_threshold() == thresholds
        assert not gc.isenabled()
    finally:
        if was_enabled:
            gc.enable()


def test_stopping_gives_python_its_full_collections_back():
    thresholds = gc.get_threshold()
    collections = FullCollectionsBetweenFrames()
    collections.start()
    assert gc.get_threshold() != thresholds
    collections.stop()

    assert gc.get_threshold() == thresholds
    assert gc.get_freeze_count() == 0


def test_a_python_that_collects_its_oldest_objects_a_little_at_a_time_is_left_to_it():
    """Python 3.14.0 has no full collections of its own and reads as a threshold of 0 for its
    oldest objects."""
    thresholds = gc.get_threshold()
    frozen = gc.get_freeze_count()
    gc.set_threshold(thresholds[0], thresholds[1], 0)
    try:
        collections = FullCollectionsBetweenFrames()
        collections.start()
        collections.collect_when_due()
        assert gc.get_threshold() == (thresholds[0], thresholds[1], 0)
        assert gc.get_freeze_count() == frozen
    finally:
        gc.set_threshold(*thresholds)
