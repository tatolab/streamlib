// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A start refused for each cause the runtime refuses one for, each read as a kind of its own.

use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

use super::*;
use crate::core::runtime::streams_loaded_in_this_runtime::machine_state_directory::StreamFailureKind;

/// A start its caller makes while it holds graph edits of the stream open is refused as
/// `graph_edits_held_open`, and the stream starts once the edits close.
///
/// Mental-revert: a start that kept one kind for every cause reads as `start_refused`.
#[test]
#[serial]
fn a_start_inside_open_graph_edits_is_refused_as_graph_edits_held_open() {
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let stream = an_empty_stream_loaded_into(&runner, project_directory.path(), "edits");
    let open_edits = Arc::clone(&stream)
        .open_a_graph_edit_batch_of_this_stream()
        .expect("a batch of graph edits opens");

    let refusal = stream
        .start()
        .expect_err("a start inside open graph edits is refused");

    assert_eq!(refusal.kind, StreamFailureKind::GraphEditsHeldOpen);
    assert_eq!(
        refusal.kind.on_the_wire(),
        DiagnosticKindOnTheWire::GraphEditsHeldOpen
    );
    assert!(
        refusal.to_string().contains("holds graph edits of it open"),
        "{refusal}"
    );
    drop(open_edits);
    runner.shut_down().expect("the engine shuts down");
}

/// A start of a stream whose shutdown was requested is refused as `stream_shutting_down`.
#[test]
#[serial]
fn a_start_of_a_stream_shutting_down_is_refused_as_stream_shutting_down() {
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let stream = an_empty_stream_loaded_into(&runner, project_directory.path(), "ending");
    stream
        .this_streams_shutdown_escalation()
        .raise_to_graceful();

    let refusal = stream
        .start()
        .expect_err("a start of a stream shutting down is refused");

    assert_eq!(refusal.kind, StreamFailureKind::StreamShuttingDown);
    assert_eq!(
        refusal.kind.on_the_wire(),
        DiagnosticKindOnTheWire::StreamShuttingDown
    );
    assert!(
        refusal
            .to_string()
            .contains("its shutdown has been requested"),
        "{refusal}"
    );
}

/// A start the engine cannot give a GPU context, its setup of the context refused, is refused
/// as `gpu_context_not_made`, carrying the engine's refusal.
#[test]
#[serial]
fn a_start_given_no_gpu_context_is_refused_as_gpu_context_not_made() {
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    runner
        .install_setup_hook(|_| Err(Error::Configuration("the GPU setup is refused".into())))
        .expect("a hook installed before any start is queued");
    let stream = an_empty_stream_loaded_into(&runner, project_directory.path(), "no-gpu");

    let refusal = stream
        .start()
        .expect_err("a start given no GPU context is refused");

    assert_eq!(refusal.kind, StreamFailureKind::GpuContextNotMade);
    assert_eq!(
        refusal.kind.on_the_wire(),
        DiagnosticKindOnTheWire::GpuContextNotMade
    );
    assert!(
        matches!(
            refusal.refusal,
            Error::EngineResourceRefusedAtAStreamsStart(_)
        ),
        "{refusal:?}"
    );
    assert!(
        refusal.to_string().contains("the GPU setup is refused"),
        "{refusal}"
    );
    runner.shut_down().expect("the engine shuts down");
}

/// Each cause of a refused start is answered as a kind of its own, none as the catch-all
/// `start_refused`; a record written before the causes had kinds still reads as one.
#[test]
fn each_cause_of_a_refused_start_reads_as_a_kind_of_its_own() {
    let causes = [
        StreamFailureKind::StreamShuttingDown,
        StreamFailureKind::GraphEditsHeldOpen,
        StreamFailureKind::GpuContextNotMade,
        StreamFailureKind::StreamClockNotRunnable,
        StreamFailureKind::StreamClockBoardNotMade,
        StreamFailureKind::GraphCompileFailed,
        StreamFailureKind::StepCoordinatorNotStarted,
    ];
    let kinds: std::collections::HashSet<DiagnosticKindOnTheWire> =
        causes.iter().map(|cause| cause.on_the_wire()).collect();
    assert_eq!(kinds.len(), causes.len(), "two causes read as one kind");
    assert!(!kinds.contains(&DiagnosticKindOnTheWire::StartRefused));
    assert_eq!(
        StreamFailureKind::StartRefused.on_the_wire(),
        DiagnosticKindOnTheWire::StartRefused
    );
}

/// No kind of a refused start is recovered by restarting the playback: each the runtime starts
/// again by itself names waiting for that start, or fixing the code that keeps it refused, and a
/// stream refused because its shutdown was requested is loaded again.
///
/// Mental-revert: a refused start that still named `restart_the_playback` sent a person to Stop
/// and Play a stream the runtime starts again by itself.
#[test]
fn no_kind_of_a_refused_start_is_recovered_by_restarting_the_playback() {
    use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticRecoveryOnTheWire;

    let recoveries = [
        (
            StreamFailureKind::StartRefused,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
        (
            StreamFailureKind::StreamShuttingDown,
            DiagnosticRecoveryOnTheWire::RetryTheLoad,
        ),
        (
            StreamFailureKind::GraphEditsHeldOpen,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
        (
            StreamFailureKind::GpuContextNotMade,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
        (
            StreamFailureKind::StreamClockNotRunnable,
            DiagnosticRecoveryOnTheWire::FixTheCode,
        ),
        (
            StreamFailureKind::StreamClockBoardNotMade,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
        (
            StreamFailureKind::GraphCompileFailed,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
        (
            StreamFailureKind::StepCoordinatorNotStarted,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
    ];
    for (kind, recovery) in recoveries {
        assert_eq!(kind.on_the_wire().recovery(), recovery, "{kind:?}");
        assert_ne!(
            kind.on_the_wire().recovery(),
            DiagnosticRecoveryOnTheWire::RestartThePlayback,
            "{kind:?}"
        );
        assert_eq!(
            kind.is_a_refused_start_the_runtime_makes_again(),
            kind != StreamFailureKind::StreamShuttingDown,
            "{kind:?}"
        );
    }
}
