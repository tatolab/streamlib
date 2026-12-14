# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Batched kernel dispatch, from Python.

Dispatching on its own is synchronous: every call submits and blocks until the
GPU work retires. That is the contract, and it does not change here — what
changes is that a multi-pass filter stops paying it per pass. Two passes inside
one `kernel_dispatch_batch()` scope cost one round trip, one submission and one
fence wait, and the scope still returns with every write visible.

What is worth breaking a build over is that the scope really is all-or-nothing:
a raise inside it submits nothing rather than publishing a half-processed
frame, and the engine is left able to run the next batch. The submission and
stall counts themselves are asserted engine-side, where they are observable —
`cargo test -p streamlib-engine
a_batch_costs_one_submission_and_one_stall_where_separate_dispatches_cost_n`.

Every probe runs in its own node interpreter and reports one
`MARKER:PROBE_RESULT` JSON line; each test starts the probe's project on
`tatolabd` and asserts on that line.
"""

from collections.abc import Callable

import pytest

import compute_kernel_projects
from runtime_process_under_test import RuntimeProcessUnderTest

pytestmark = pytest.mark.requires_gpu

PROBE_PROJECTS = {
    "TwoPassBatchProbe": compute_kernel_projects.two_pass_batch_probe_alone,
    "BatchExceptionProbe": compute_kernel_projects.batch_exception_probe_alone,
    "BatchRefusalProbe": compute_kernel_projects.batch_refusal_probe_alone,
}


def run_probe(
    start_tatolabd_running_project: "Callable[..., RuntimeProcessUnderTest]", probe_class_name: str
) -> dict:
    """One probe, one observation dict — or a failure carrying the probe's own
    traceback, which names the cause better than a missing marker."""
    tatolabd = start_tatolabd_running_project(PROBE_PROJECTS[probe_class_name])
    observation = tatolabd.await_marker("PROBE_RESULT")
    tatolabd.interrupt()
    tatolabd.await_clean_exit()
    assert isinstance(observation, dict), f"no parseable probe result:\n{tatolabd.stderr_text}"
    if "failure" in observation:
        pytest.fail(f"the probe raised in its node interpreter:\n{observation['failure']}")
    return observation


def test_a_two_pass_filter_runs_as_one_batch(start_tatolabd_running_project):
    """The change file's own demo, written the way a user writes it: two
    kernels, an intermediate surface, one scope."""
    observed = run_probe(start_tatolabd_running_project, "TwoPassBatchProbe")

    assert observed["first_scope_returned"] is True

    # Compared as a set, not chained: `a != b != c` is `(a != b) and (b != c)`,
    # which never compares the source against the output — the pair this is
    # here to rule out.
    chain_surface_ids = [
        observed["source_surface_id"],
        observed["intermediate_surface_id"],
        observed["output_surface_id"],
    ]
    assert len(set(chain_surface_ids)) == 3, (
        f"a two-pass chain runs over three distinct surfaces: {chain_surface_ids}"
    )


def test_a_batch_scope_leaves_the_engines_recorder_ready_for_the_next_one(
    start_tatolabd_running_project,
):
    """The engine's batch recorder is shared and long-lived, and `begin()`
    refuses while a recording is in progress. So a second scope over the same
    surfaces is what catches a first scope that failed to close one — the
    probe reports the refusal rather than raising, so a regression names it."""
    observed = run_probe(start_tatolabd_running_project, "TwoPassBatchProbe")
    assert observed["second_scope_error"] is None, (
        "the second batch must run; a 'recording is already in progress' here "
        f"means the first scope stranded the recorder: {observed['second_scope_error']}"
    )


def test_a_raise_inside_a_batch_propagates_unsuppressed(start_tatolabd_running_project):
    """Discarding the batch is not swallowing the exception — `__exit__`
    returns False, so the raise reaches the author."""
    observed = run_probe(start_tatolabd_running_project, "BatchExceptionProbe")
    assert observed["propagated"] == "the block did not finish", (
        "the exception that discarded the batch must reach the caller"
    )


def test_a_batch_discarded_by_a_raise_leaves_the_engine_usable(start_tatolabd_running_project):
    """Nothing was submitted, and nothing was stranded: the probe runs a fresh
    batch after the discarded one and it completes."""
    observed = run_probe(start_tatolabd_running_project, "BatchExceptionProbe")
    assert observed["dispatched_after_the_raise"] is True


def test_a_binding_the_shader_does_not_declare_is_refused_at_the_dispatch_line(
    start_tatolabd_running_project,
):
    """Checked where it is written, not when the scope closes — a batch that
    only failed at `__exit__` would point at the wrong line."""
    observed = run_probe(start_tatolabd_running_project, "BatchRefusalProbe")

    unknown = observed["unknown"]
    assert "sharpen_amount" in unknown, f"must name the unknown binding: {unknown}"
    assert "unbrightened_image" in unknown and "brightened_image" in unknown, (
        f"must name what the shader does declare: {unknown}"
    )


def test_one_kernel_past_its_descriptor_ring_in_a_batch_is_refused_saying_why(
    start_tatolabd_running_project,
):
    """Each dispatch records through a slot of its kernel's descriptor ring, so
    one kernel runs twice in a batch, and a third dispatch of it is refused
    when the batch runs, naming the dispatch."""
    observed = run_probe(start_tatolabd_running_project, "BatchRefusalProbe")

    past_its_ring = observed["one_kernel_past_its_ring"]
    assert "descriptor ring" in past_its_ring, (
        f"must say why the kernel cannot run again: {past_its_ring}"
    )
    assert "dispatch 2" in past_its_ring, (
        f"must name the dispatch past the ring: {past_its_ring}"
    )


def test_a_batch_that_has_already_run_refuses_a_further_dispatch(
    start_tatolabd_running_project,
):
    """The scope is the batch's whole life. Holding the object past the block
    and dispatching into it says so rather than quietly collecting work that
    will never run."""
    observed = run_probe(start_tatolabd_running_project, "BatchRefusalProbe")

    after = observed["after_the_scope"]
    assert "already run" in after, f"must say the batch is spent: {after}"
    assert "kernel_dispatch_batch()" in after, (
        f"must name what to open for the next one: {after}"
    )


def test_a_batch_that_was_never_entered_refuses_rather_than_swallowing_the_work(
    start_tatolabd_running_project,
):
    """`__exit__` is the only thing that sends, so dispatching into a batch
    nobody entered would collect GPU work that silently never runs — the shape
    the ADR rejected an explicit `publish()` over. It refuses instead, naming
    the `with` form."""
    observed = run_probe(start_tatolabd_running_project, "BatchRefusalProbe")

    never_entered = observed["never_entered"]
    assert "never entered" in never_entered, (
        f"must say the scope was never entered: {never_entered}"
    )
    assert "with ctx.gpu_full_access.kernel_dispatch_batch()" in never_entered, (
        f"must show the form that works: {never_entered}"
    )
