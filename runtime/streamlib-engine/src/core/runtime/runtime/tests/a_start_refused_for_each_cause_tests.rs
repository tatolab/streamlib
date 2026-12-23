// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A start refused for each cause the runtime refuses one for, each read as a kind of its own.

use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticKindOnTheWire;

use super::*;
use crate::core::runtime::projects_loaded_in_this_runtime::machine_state_directory::ProjectFailureKind;

/// A start its caller makes while it holds graph edits of the comp open is refused as
/// `graph_edits_held_open`, and the comp starts once the edits close.
///
/// Mental-revert: a start that kept one kind for every cause reads as `start_refused`.
#[test]
#[serial]
fn a_start_inside_open_graph_edits_is_refused_as_graph_edits_held_open() {
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "edits");
    let open_edits = Arc::clone(&project)
        .open_a_graph_edit_batch_of_this_comp()
        .expect("a batch of graph edits opens");

    let refusal = project
        .start()
        .expect_err("a start inside open graph edits is refused");

    assert_eq!(refusal.kind, ProjectFailureKind::GraphEditsHeldOpen);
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

/// A start of a project whose shutdown was requested is refused as `project_shutting_down`.
#[test]
#[serial]
fn a_start_of_a_project_shutting_down_is_refused_as_project_shutting_down() {
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "ending");
    project
        .this_projects_shutdown_escalation()
        .raise_to_graceful();

    let refusal = project
        .start()
        .expect_err("a start of a project shutting down is refused");

    assert_eq!(refusal.kind, ProjectFailureKind::ProjectShuttingDown);
    assert_eq!(
        refusal.kind.on_the_wire(),
        DiagnosticKindOnTheWire::ProjectShuttingDown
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
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "no-gpu");

    let refusal = project
        .start()
        .expect_err("a start given no GPU context is refused");

    assert_eq!(refusal.kind, ProjectFailureKind::GpuContextNotMade);
    assert_eq!(
        refusal.kind.on_the_wire(),
        DiagnosticKindOnTheWire::GpuContextNotMade
    );
    assert!(
        matches!(
            refusal.refusal,
            Error::EngineResourceRefusedAtAProjectsStart(_)
        ),
        "{refusal:?}"
    );
    assert!(
        refusal.to_string().contains("the GPU setup is refused"),
        "{refusal}"
    );
    runner.shut_down().expect("the engine shuts down");
}

/// A start on the lost GPU is refused as `gpu_lost`, naming the GPU.
///
/// Mental-revert: started all the same, the project runs until its step barrier finds the GPU
/// lost and shuts it down, so opening it again shows it running and then gone.
#[cfg(target_os = "linux")]
#[test]
#[serial]
fn a_start_on_the_lost_gpu_is_refused_as_gpu_lost() {
    use crate::vulkan::rhi::device::device_loss::loss_faked_under_test::with_the_gpu_lost_on_this_thread;

    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = an_empty_project_loaded_into(&runner, project_directory.path(), "lost-gpu");

    let refusal = with_the_gpu_lost_on_this_thread(|| project.start())
        .expect_err("a start on the lost GPU is refused");

    assert_eq!(refusal.kind, ProjectFailureKind::GpuLost);
    assert_eq!(refusal.kind.on_the_wire(), DiagnosticKindOnTheWire::GpuLost);
    assert!(
        refusal
            .to_string()
            .contains("is lost (VK_ERROR_DEVICE_LOST)"),
        "{refusal}"
    );
    runner.shut_down().expect("the engine shuts down");
}

/// Each cause of a refused start is answered as a kind of its own.
#[test]
fn each_cause_of_a_refused_start_reads_as_a_kind_of_its_own() {
    let causes = [
        ProjectFailureKind::ProjectShuttingDown,
        ProjectFailureKind::GraphEditsHeldOpen,
        ProjectFailureKind::GpuContextNotMade,
        ProjectFailureKind::GpuLost,
        ProjectFailureKind::ProjectClockNotRunnable,
        ProjectFailureKind::ProjectClockBoardNotMade,
        ProjectFailureKind::GraphCompileFailed,
        ProjectFailureKind::StepCoordinatorNotStarted,
    ];
    let kinds: std::collections::HashSet<DiagnosticKindOnTheWire> =
        causes.iter().map(|cause| cause.on_the_wire()).collect();
    assert_eq!(kinds.len(), causes.len(), "two causes read as one kind");
}

/// Each kind of a refused start the runtime starts again by itself names waiting for that start,
/// fixing the code that keeps it refused, or restarting the runtime for a lost GPU, and a project refused because its shutdown was
/// requested is loaded again.
#[test]
fn each_kind_of_a_refused_start_names_its_recovery() {
    use streamlib_runtime_client_contract::local_api_wire_contract::DiagnosticRecoveryOnTheWire;

    let recoveries = [
        (
            ProjectFailureKind::ProjectShuttingDown,
            DiagnosticRecoveryOnTheWire::RetryTheLoad,
        ),
        (
            ProjectFailureKind::GraphEditsHeldOpen,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
        (
            ProjectFailureKind::GpuContextNotMade,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
        (
            ProjectFailureKind::GpuLost,
            DiagnosticRecoveryOnTheWire::RestartTheRuntime,
        ),
        (
            ProjectFailureKind::ProjectClockNotRunnable,
            DiagnosticRecoveryOnTheWire::FixTheCode,
        ),
        (
            ProjectFailureKind::ProjectClockBoardNotMade,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
        (
            ProjectFailureKind::GraphCompileFailed,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
        (
            ProjectFailureKind::StepCoordinatorNotStarted,
            DiagnosticRecoveryOnTheWire::WaitForTheStart,
        ),
    ];
    for (kind, recovery) in recoveries {
        assert_eq!(kind.on_the_wire().recovery(), recovery, "{kind:?}");
        assert_eq!(
            kind.is_a_refused_start_the_runtime_makes_again(),
            kind != ProjectFailureKind::ProjectShuttingDown,
            "{kind:?}"
        );
    }
}
