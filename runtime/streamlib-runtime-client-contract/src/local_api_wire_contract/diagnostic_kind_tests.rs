// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The diagnostic kinds of a node's failure and a refused start, as the wire carries them.

use super::*;

/// Each cause that fails a node or refuses a start is spelled as the wire carries it, with the
/// recovery its kind takes, and reads back as itself.
#[test]
fn each_node_failure_and_start_refusal_kind_is_spelled_as_the_wire_carries_it() {
    let spelled = [
        (
            DiagnosticKindOnTheWire::NodeStartFailed,
            "node_start_failed",
            "change_an_input",
        ),
        (
            DiagnosticKindOnTheWire::NodeFailedItself,
            "node_failed_itself",
            "change_an_input",
        ),
        (
            DiagnosticKindOnTheWire::HelperProcessStoppedAnswering,
            "helper_process_stopped_answering",
            "wait_while_the_runtime_retries",
        ),
        (
            DiagnosticKindOnTheWire::HelperProcessKeepsDying,
            "helper_process_keeps_dying",
            "fix_the_code",
        ),
        (
            DiagnosticKindOnTheWire::HelperProcessNotRestarted,
            "helper_process_not_restarted",
            "wait_while_the_runtime_retries",
        ),
        (
            DiagnosticKindOnTheWire::NodePacesItselfInASteppedClock,
            "node_paces_itself_in_a_stepped_clock",
            "fix_the_code",
        ),
        (
            DiagnosticKindOnTheWire::NodeSetupRefused,
            "node_setup_refused",
            "change_an_input",
        ),
        (
            DiagnosticKindOnTheWire::CaptureDeviceAccessNeverAskedFor,
            "capture_device_access_never_asked_for",
            "close_and_open_the_project",
        ),
        (
            DiagnosticKindOnTheWire::DeviceStreamFormatNeverSettled,
            "device_stream_format_never_settled",
            "change_an_input",
        ),
        (
            DiagnosticKindOnTheWire::NodeIsolationTierUntrusted,
            "node_isolation_tier_untrusted",
            "fix_the_code",
        ),
        (
            DiagnosticKindOnTheWire::ShaderNodeInACycle,
            "shader_node_in_a_cycle",
            "fix_the_link",
        ),
        (
            DiagnosticKindOnTheWire::NodePanicked,
            "node_panicked",
            "fix_the_code",
        ),
        (
            DiagnosticKindOnTheWire::ProjectShuttingDown,
            "project_shutting_down",
            "retry_the_load",
        ),
        (
            DiagnosticKindOnTheWire::GraphEditsHeldOpen,
            "graph_edits_held_open",
            "wait_for_the_start",
        ),
        (
            DiagnosticKindOnTheWire::GpuContextNotMade,
            "gpu_context_not_made",
            "wait_for_the_start",
        ),
        (
            DiagnosticKindOnTheWire::ProjectClockNotRunnable,
            "project_clock_not_runnable",
            "fix_the_code",
        ),
        (
            DiagnosticKindOnTheWire::ProjectClockBoardNotMade,
            "project_clock_board_not_made",
            "wait_for_the_start",
        ),
        (
            DiagnosticKindOnTheWire::GraphCompileFailed,
            "graph_compile_failed",
            "wait_for_the_start",
        ),
        (
            DiagnosticKindOnTheWire::StepCoordinatorNotStarted,
            "step_coordinator_not_started",
            "wait_for_the_start",
        ),
        (
            DiagnosticKindOnTheWire::DeviceMissing,
            "device_missing",
            "wait_while_the_runtime_retries",
        ),
        (
            DiagnosticKindOnTheWire::DeviceBusy,
            "device_busy",
            "wait_while_the_runtime_retries",
        ),
        (
            DiagnosticKindOnTheWire::DeviceNotPermitted,
            "device_not_permitted",
            "wait_while_the_runtime_retries",
        ),
        (
            DiagnosticKindOnTheWire::DeviceListNotRead,
            "device_list_not_read",
            "wait_while_the_runtime_retries",
        ),
        (
            DiagnosticKindOnTheWire::DeviceStreamEndedByTheRuntime,
            "device_stream_ended_by_the_runtime",
            "wait_while_the_runtime_retries",
        ),
        (
            DiagnosticKindOnTheWire::GpuLost,
            "gpu_lost",
            "restart_the_runtime",
        ),
    ];
    for (kind, kind_spelled, recovery_spelled) in spelled {
        let diagnostic = DiagnosticOnTheWire::of(
            kind,
            DiagnosticPlaceOnTheWire::Project,
            "its words".to_owned(),
        );
        let wire = serde_json::to_value(&diagnostic).unwrap();
        assert_eq!(wire["kind"], kind_spelled);
        assert_eq!(wire["recovery"], recovery_spelled);
        let read: DiagnosticOnTheWire = serde_json::from_value(wire).unwrap();
        assert_eq!(read, diagnostic);
    }
}

/// A client built before a kind was added reads it as `other`, keeping its words and the
/// recovery the runtime sent.
///
/// Mental-revert: a kind set read only among the kinds this client knows fails the whole
/// diagnostic on a kind added after it.
#[test]
fn a_diagnostic_kind_this_client_does_not_know_reads_as_other() {
    let read: DiagnosticOnTheWire = serde_json::from_value(serde_json::json!({
        "kind": "a_kind_added_after_this_client",
        "place": { "on": "node", "node_id": "n-1", "node_name": "camera" },
        "words": "setup failed: no camera",
        "recovery": "wait_while_the_runtime_retries",
    }))
    .unwrap();
    assert_eq!(read.kind, DiagnosticKindOnTheWire::Other);
    assert_eq!(read.words, "setup failed: no camera");
    assert_eq!(
        read.recovery,
        DiagnosticRecoveryOnTheWire::WaitWhileTheRuntimeRetries
    );
}

/// Contract 6 has no catch-all kind and no recovery that restarts a playback: `node_failed` and
/// `start_refused` read as kinds this client does not know, and `restart_the_playback` as a
/// recovery it does not know.
///
/// Mental-revert: keeping any of the three as a variant reads it back as itself.
#[test]
fn the_catch_all_kinds_and_the_playback_restart_are_not_in_the_contract() {
    for retired_kind in ["node_failed", "start_refused"] {
        assert_eq!(
            serde_json::from_value::<DiagnosticKindOnTheWire>(serde_json::json!(retired_kind))
                .unwrap(),
            DiagnosticKindOnTheWire::Other,
            "`{retired_kind}` is not a kind of contract 6"
        );
    }
    assert_eq!(
        serde_json::from_value::<DiagnosticRecoveryOnTheWire>(serde_json::json!(
            "restart_the_playback"
        ))
        .unwrap(),
        DiagnosticRecoveryOnTheWire::RetryTheLoad
    );
}
