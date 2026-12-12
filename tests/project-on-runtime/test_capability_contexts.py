# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The capability-typed contexts hooks receive, proven against a running engine.

Full-access hooks (`setup`/`teardown`/`start`/`stop`) get
`RuntimeContextFullAccess`; the limited hook (`process`) gets
`RuntimeContextLimitedAccess` with no `gpu_full_access` at all. An output pin
writes outside the hooks, which is what the manual-source pattern is built on.

Every probe runs in its own node interpreter and reports one
`MARKER:PROBE_RESULT` JSON line; each test starts the probe's project on
`tatolabd` and asserts on that line. Nothing in an observation is a live
object — types travel as their names, because the observation crosses a
process boundary.
"""

from collections.abc import Callable

import pytest

import capability_context_projects
from capability_context_probes import (
    EXPLICIT_TIMESTAMP_NS,
    SURFACE_HEIGHT,
    SURFACE_WIDTH,
)
from engine_media_clock import engine_media_clock_now_ns
from runtime_process_under_test import RuntimeProcessUnderTest

pytestmark = pytest.mark.requires_gpu

PROJECT_BY_SCENARIO = {
    "SetupContextProbe": capability_context_projects.setup_context_probe_alone,
    "ProcessContextProbe": capability_context_projects.process_context_probe_alone,
    "FieldsProbe": capability_context_projects.fields_probe_alone,
    "TimeProbe": capability_context_projects.time_probe_alone,
    "ContextStasher": capability_context_projects.context_stasher_alone,
    "PixelBufferAcquirer": capability_context_projects.pixel_buffer_acquirer_alone,
    "RepeatedPixelBufferAcquirer": capability_context_projects.repeated_pixel_buffer_acquirer_alone,
    "WorkerThreadPrivilegedConstructor": capability_context_projects.worker_thread_privileged_constructor_alone,
    "probe_with_input_values": capability_context_projects.one_fields_probe_with_gain_and_label,
    "explicit_timestamp": (
        capability_context_projects.an_explicitly_stamped_source_into_a_timestamp_collecting_sink
    ),
    "default_timestamp": (
        capability_context_projects.a_default_stamped_source_into_a_timestamp_collecting_sink
    ),
    "worker_thread_source": (
        capability_context_projects.a_worker_thread_source_into_a_worker_thread_bag_sink
    ),
}


def run_probe(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]",
    scenario: str,
) -> dict:
    """One scenario, one observation dict — or a failure carrying the probe's
    own traceback, which names the cause better than a missing marker."""
    tatolabd = start_tatolabd_running_project(PROJECT_BY_SCENARIO[scenario])
    observation = tatolabd.await_marker("PROBE_RESULT")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert isinstance(observation, dict), f"no parseable probe result:\n{tatolabd.stderr_text}"
    if "failure" in observation:
        pytest.fail(f"the probe raised in its node interpreter:\n{observation['failure']}")
    return observation


# ---------------------------------------------------------------------------
# Which context type reaches which hook
# ---------------------------------------------------------------------------


def test_setup_receives_the_full_access_context_with_gpu_full_access(
    start_tatolabd_running_project,
):
    observation = run_probe(start_tatolabd_running_project, "SetupContextProbe")
    assert observation["context_type"] == "RuntimeContextFullAccess"
    assert observation["gpu_full_access_type"] == "GpuContextFullAccess"
    assert observation["gpu_limited_access_type"] == "GpuContextLimitedAccess"


def test_process_receives_the_limited_context_without_gpu_full_access(
    start_tatolabd_running_project,
):
    """The capability split: reaching for the privileged GPU view from
    `process` is an `AttributeError`, not a quietly-working escape hatch."""
    observation = run_probe(start_tatolabd_running_project, "ProcessContextProbe")
    assert observation["context_type"] == "RuntimeContextLimitedAccess"
    assert observation["gpu_full_access"] == "attribute_error"
    assert observation["gpu_limited_access_type"] == "GpuContextLimitedAccess"


# ---------------------------------------------------------------------------
# A node's value inputs and ctx.time
# ---------------------------------------------------------------------------


def test_a_nodes_value_inputs_hold_the_values_it_was_added_with_at_its_first_build(
    start_tatolabd_running_project,
):
    observation = run_probe(start_tatolabd_running_project, "probe_with_input_values")
    assert observation["inputs_at_its_first_build"] == {"gain": 2.5, "label": "left"}


def test_a_nodes_value_inputs_hold_their_defaults_when_nothing_was_passed(
    start_tatolabd_running_project,
):
    observation = run_probe(start_tatolabd_running_project, "FieldsProbe")
    assert observation["inputs_at_its_first_build"] == {"gain": 0.0, "label": ""}


def test_ctx_time_is_the_engine_media_clock_in_nanoseconds(start_tatolabd_running_project):
    """Two kernel reads bracket `ctx.time`, so the value is provably the
    engine's media-clock domain.

    The bracket is taken inside the helper process, which is the point: the
    clock has to be the machine's, comparable across processes, not each
    interpreter's own epoch.
    """
    observation = run_probe(start_tatolabd_running_project, "TimeProbe")
    assert observation["before"] <= observation["context_time"] <= observation["after"]


# ---------------------------------------------------------------------------
# Write timestamps, explicit and default
# ---------------------------------------------------------------------------


def test_an_explicit_write_timestamp_reaches_the_reader_unchanged(
    start_tatolabd_running_project,
):
    observation = run_probe(start_tatolabd_running_project, "explicit_timestamp")
    assert observation["timestamp_ns"] == EXPLICIT_TIMESTAMP_NS


def test_a_default_write_timestamp_is_the_engine_media_clock(start_tatolabd_running_project):
    """The stamp a writer defaults to is the machine's media clock, so it
    is comparable against one a reader takes in a different process."""
    before_run = engine_media_clock_now_ns()
    observation = run_probe(start_tatolabd_running_project, "default_timestamp")
    after_run = engine_media_clock_now_ns()
    assert before_run <= observation["timestamp_ns"] <= after_run


# ---------------------------------------------------------------------------
# What a stashed context still answers
# ---------------------------------------------------------------------------


def test_a_context_stashed_from_setup_keeps_answering(start_tatolabd_running_project):
    """A context kept past the body it was handed to still answers, because a helper process has
    no engine view to lease.

    A child owns its state outright — its node id is a local value — so there is
    nothing to expire, and nothing that could dangle.
    """
    observation = run_probe(start_tatolabd_running_project, "ContextStasher")
    assert observation["stashed_node_id"]


# ---------------------------------------------------------------------------
# The manual-source pattern
# ---------------------------------------------------------------------------


def test_an_output_pin_still_writes_from_a_worker_thread_the_node_started(
    start_tatolabd_running_project,
):
    """An output pin is deliberately not hook-bound: a manual source writes it
    from its own thread and keeps producing between hooks."""
    observation = run_probe(start_tatolabd_running_project, "worker_thread_source")
    assert observation["message"] == {"origin": "worker-thread"}


# ---------------------------------------------------------------------------
# Per-frame arity: the ctx parameter is required
# ---------------------------------------------------------------------------


def test_a_zero_argument_per_frame_function_fails_loudly_with_a_type_error(
    start_tatolabd_running_project,
):
    """A per-frame function takes the ctx parameter; one taking none must TypeError by name in
    the log, never be silently invoked without a context."""
    tatolabd = start_tatolabd_running_project(capability_context_projects.zero_argument_process)
    tatolabd.await_stderr_containing("process() raised")
    tatolabd.await_stderr_containing("TypeError")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert "MARKER:HOOK_BODY_RAN" not in tatolabd.stderr_text + tatolabd.stdout_text, (
        "the zero-arg per-frame body ran — the host invoked it without a context"
    )


# ---------------------------------------------------------------------------
# GPU surfaces from a hook
# ---------------------------------------------------------------------------


def test_a_hook_acquires_a_pixel_buffer_and_reaches_its_pixels(start_tatolabd_running_project):
    observation = run_probe(start_tatolabd_running_project, "PixelBufferAcquirer")
    assert isinstance(observation["surface_id"], str) and observation["surface_id"]
    assert (observation["width"], observation["height"]) == (
        SURFACE_WIDTH,
        SURFACE_HEIGHT,
    )
    # The exchange surface itself is covered by `test_pixel_exchange.py`;
    # here it only has to be reachable from a hook.
    assert observation["pixel_access_shape"] == [SURFACE_HEIGHT, SURFACE_WIDTH, 4]


def test_a_closed_pixel_buffer_returns_its_pool_slot(start_tatolabd_running_project):
    """Acquire and close beyond the pool depth — every acquire must succeed.

    Regression lock on a real leak: the acquire's surface-store check-in parks a
    strong clone of the buffer in the store, and the pool frees a slot only once
    the strong count returns to 1. Before the fix, `close()` dropped only the
    handle's own clone, so the fifth acquire of any shape failed with "All pixel
    buffers are currently in use" — a per-tick acquirer was dead after one pool
    depth's worth of frames.

    Cross-process it also locks the release round trip: a child's close owes the
    parent a `release_handle`, and a dropped one leaks the slot just the same.
    """
    observation = run_probe(start_tatolabd_running_project, "RepeatedPixelBufferAcquirer")
    assert observation["outcomes"] == ["ok"] * 8, (
        f"a closed pixel buffer did not return its pool slot: {observation['outcomes']}"
    )


def test_a_worker_thread_constructs_privileged_resources_like_the_native_camera(
    start_tatolabd_running_project,
):
    """The camera's shape, from Python: keep the capabilities the body is handed, build
    privileged resources from a thread the node owns.

    `camera_linux.rs` is the reference — its capture thread holds only
    `GpuContextLimitedAccess` and reaches for privileged construction once at
    thread start. What differs here is the spelling, not the reach: each
    privileged call is its own round trip to the parent, and `escalate`'s
    callback refuses because a scope is the one thing that cannot cross.
    """
    observation = run_probe(start_tatolabd_running_project, "WorkerThreadPrivilegedConstructor")
    assert observation["privileged_surface_id"], (
        "the privileged capability did not produce a surface from a worker thread"
    )
    assert observation["waited_for_device_idle"]
    assert observation["limited_surface_id"]
    assert "atomic" in observation["escalate_refusal"], (
        f"the escalate refusal should say what actually cannot cross: "
        f"{observation['escalate_refusal']!r}"
    )
