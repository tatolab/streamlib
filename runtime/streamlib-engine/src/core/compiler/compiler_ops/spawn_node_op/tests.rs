// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::context::{GpuContext, GpuContextLimitedAccess};
use crate::core::graph::HowItRunsOnTheBeat;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

#[test]
fn untrusted_tier_gate_refuses_and_marks_error() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Idle));
    let proc_id = NodeRunId::from("test.untrusted");
    let grant = full_access_grant_or_fail_the_node_as_untrusted(
        IsolationTier::Untrusted,
        &state,
        &proc_id,
        "setup()",
    );
    assert!(
        grant.is_none(),
        "untrusted tier must not yield a FullAccess grant"
    );
    assert_eq!(
        state.current(),
        NodeState::Error,
        "the refused untrusted setup must mark the node Error"
    );
    assert_eq!(
        state.failure().map(|failure| failure.cause.on_the_wire()),
        Some(DiagnosticKindOnTheWire::NodeIsolationTierUntrusted)
    );
}

/// A node whose thread panics, in its setup or a frame, fails for good as panicked, with
/// what the panic said; a thread that ends without one leaves the node's state alone.
///
/// Mental-revert: without the catch the panic ends the thread and the node reads as
/// running forever.
#[test]
fn a_node_whose_thread_panics_fails_as_panicked() {
    let state = ObservableNodeState::new(NodeState::Running);
    fail_the_node_as_panicked_when_its_thread_panics(&NodeRunId::from("Pcamera"), &state, || {
        panic!("index out of bounds: the len is 3 but the index is 7")
    });
    assert_eq!(state.current(), NodeState::Error);
    let failure = state.failure().expect("the panic is the failure");
    assert_eq!(
        failure.cause.on_the_wire(),
        DiagnosticKindOnTheWire::NodePanicked
    );
    assert_eq!(
        failure.words,
        "its thread panicked: index out of bounds: the len is 3 but the index is 7"
    );

    let ended_cleanly = ObservableNodeState::new(NodeState::Running);
    fail_the_node_as_panicked_when_its_thread_panics(
        &NodeRunId::from("Pcamera"),
        &ended_cleanly,
        || {},
    );
    assert_eq!(ended_cleanly.current(), NodeState::Running);
    assert_eq!(ended_cleanly.failure(), None);
}

#[test]
fn trusted_tier_gate_yields_grant_and_leaves_state() {
    let state = Arc::new(ObservableNodeState::new(NodeState::Idle));
    let proc_id = NodeRunId::from("test.trusted");
    let grant = full_access_grant_or_fail_the_node_as_untrusted(
        IsolationTier::TrustedInstalled,
        &state,
        &proc_id,
        "setup()",
    );
    assert!(
        grant.is_some(),
        "trusted tier must yield a FullAccess grant"
    );
    assert_eq!(
        state.current(),
        NodeState::Idle,
        "the trusted path must not touch node state"
    );
}

fn gpu_or_skip(test_name: &str) -> Option<GpuContext> {
    match GpuContext::init_for_platform_sync() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("{test_name}: no GPU device ({e}) — skipping");
            None
        }
    }
}

/// Regression for #867 — subprocess host setup must not hold the
/// escalate gate against a concurrent escalate from the
/// bridge's escalate worker.
///
/// Reproduces the deadlock the engine fix prevents: a setup body
/// (simulating a subprocess host's `__generated_setup` IPC wait)
/// blocks on another thread that's trying to acquire its own
/// `sandbox.escalate` (simulating the bridge's escalate worker). With
/// the fix, `run_setup_phase` for `Python` / `TypeScript` skips
/// the outer wrap so the concurrent escalate proceeds and the
/// setup body completes. Mentally revert the runtime branch
/// (always wrap in `sandbox.escalate`) — this test hangs past
/// the 5-second timeout and fails.
#[test]
fn subprocess_host_setup_phase_does_not_block_concurrent_escalate() {
    const TEST: &str = "subprocess_host_setup_phase_does_not_block_concurrent_escalate";
    let Some(gpu) = gpu_or_skip(TEST) else {
        return;
    };

    let runtime = NodeRuntime::Python;
    let gpu_handle = gpu.clone();
    let result = run_setup_phase(runtime.clone(), &gpu, || {
        let sandbox = GpuContextLimitedAccess::new(gpu_handle);
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            let inner = sandbox.escalate(|_full| Ok::<(), Error>(()));
            let _ = done_tx.send(inner);
        });
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| {
                Error::Runtime(format!(
                    "{TEST}: concurrent escalate did not complete within 5s \
                     (runtime={runtime:?}) — outer setup-phase wrap is holding \
                     node_setup_lock against the bridge's escalate worker \
                     (#867)"
                ))
            })?
            .map_err(|e| Error::Runtime(format!("{TEST}: inner escalate failed: {e}")))
    });
    result.unwrap_or_else(|e| panic!("{TEST} (runtime={runtime:?}): {e}"));
}

/// Mirror of [`subprocess_host_setup_phase_does_not_block_concurrent_escalate`]
/// for the Rust-runtime arm.
///
/// The historical Rust-branch wrap held the escalate gate around
/// every `setup_body`, so a concurrent escalate from another
/// thread blocked until the body returned. [`run_setup_phase`] is
/// a passthrough for every runtime, and a concurrent escalate
/// from inside the body must complete promptly because no other
/// gate-holder exists.
///
/// Mentally revert the [`run_setup_phase`] change (re-add the
/// outer `sandbox.escalate(...)` wrap) — this test hangs past
/// the 500ms inner timeout because the wrap would re-acquire the
/// gate held by the inner thread.
#[test]
fn rust_node_setup_phase_does_not_hold_gate_against_concurrent_escalate() {
    const TEST: &str = "rust_node_setup_phase_does_not_hold_gate_against_concurrent_escalate";
    let Some(gpu) = gpu_or_skip(TEST) else {
        return;
    };

    let gpu_handle = gpu.clone();
    let result = run_setup_phase(NodeRuntime::Rust, &gpu, || {
        let sandbox = GpuContextLimitedAccess::new(gpu_handle);
        let (done_tx, done_rx) = mpsc::channel();
        thread::spawn(move || {
            let inner = sandbox.escalate(|_full| Ok::<(), Error>(()));
            let _ = done_tx.send(inner);
        });
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| {
                Error::Runtime(format!(
                    "{TEST}: concurrent escalate did not complete within 5s — \
                     run_setup_phase's Rust arm appears to be holding the \
                     escalate gate against a worker-thread escalate dispatch \
                     (regression of #1072 — gate management belongs in \
                     NodeInstance::setup, not run_setup_phase)"
                ))
            })?
            .map_err(|e| Error::Runtime(format!("{TEST}: inner escalate failed: {e}")))
    });
    result.unwrap_or_else(|e| panic!("{TEST}: {e}"));
}

/// A node whose compile is abandoned after it declared how it runs, before its wiring completed,
/// holds no step and runs on no tick of the beat.
///
/// Mental-revert: without the noting the abandoned continuous node holds every step open.
#[test]
fn a_node_whose_compile_is_abandoned_before_its_wiring_holds_no_step_and_runs_on_no_tick() {
    let (mut barrier, compilers_handle) = NodeReadyBarrierComponent::new();
    let step_progress = Arc::new(StepProgressOfOneNode::default());
    declare_how_the_node_runs(
        &step_progress,
        false,
        &ProcessExecution::Continuous { interval_ms: 0 },
    );
    assert!(!step_progress.reading().lets_the_step_close(0));
    drop(compilers_handle);

    let continued = signal_ready_and_wait_for_continue(
        &mut barrier,
        &step_progress,
        &NodeRunId::from("Pabandoned"),
    );

    assert!(!continued);
    assert!(step_progress.reading().lets_the_step_close(0));
    assert_eq!(
        step_progress.reading().how_it_runs_on_the_beat,
        HowItRunsOnTheBeat::OffIt
    );
}

/// A continuous node whose thread cannot start, declared as finishing every step before its
/// thread was asked for, holds no step and runs on no tick of the beat.
///
/// Fail-without-fix: with the refusal of the thread only answered, the declaration stays, and
/// the step ledger waits on a step no thread of the node will ever finish.
#[test]
fn a_node_whose_thread_cannot_start_holds_no_step_and_runs_on_no_tick() {
    let step_progress = Arc::new(StepProgressOfOneNode::default());
    declare_how_the_node_runs(
        &step_progress,
        false,
        &ProcessExecution::Continuous { interval_ms: 0 },
    );
    assert!(!step_progress.reading().lets_the_step_close(0));
    let a_stack_no_machine_maps = 1 << 62;

    let started = start_the_nodes_thread(
        thread::Builder::new().stack_size(a_stack_no_machine_maps),
        &step_progress,
        || {},
    );

    assert!(
        started.is_err(),
        "no thread starts on a stack no machine maps"
    );
    assert!(step_progress.reading().lets_the_step_close(0));
    assert_eq!(
        step_progress.reading().how_it_runs_on_the_beat,
        HowItRunsOnTheBeat::OffIt
    );
}
