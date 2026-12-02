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
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::NodeFailedItself,
            "node_failed_itself",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::HelperProcessStoppedAnswering,
            "helper_process_stopped_answering",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::HelperProcessKeepsDying,
            "helper_process_keeps_dying",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::HelperProcessNotRestarted,
            "helper_process_not_restarted",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::NodePacesItselfInASteppedClock,
            "node_paces_itself_in_a_stepped_clock",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::NodeSetupRefused,
            "node_setup_refused",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::CaptureDeviceAccessNeverAskedFor,
            "capture_device_access_never_asked_for",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::DeviceStreamFormatNeverSettled,
            "device_stream_format_never_settled",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::NodeIsolationTierUntrusted,
            "node_isolation_tier_untrusted",
            "restart_the_playback",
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
            DiagnosticKindOnTheWire::StreamShuttingDown,
            "stream_shutting_down",
            "retry_the_load",
        ),
        (
            DiagnosticKindOnTheWire::GraphEditsHeldOpen,
            "graph_edits_held_open",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::GpuContextNotMade,
            "gpu_context_not_made",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::StreamClockNotRunnable,
            "stream_clock_not_runnable",
            "fix_the_code",
        ),
        (
            DiagnosticKindOnTheWire::StreamClockBoardNotMade,
            "stream_clock_board_not_made",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::GraphCompileFailed,
            "graph_compile_failed",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::StepCoordinatorNotStarted,
            "step_coordinator_not_started",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::DeviceMissing,
            "device_missing",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::DeviceBusy,
            "device_busy",
            "restart_the_playback",
        ),
        (
            DiagnosticKindOnTheWire::DeviceNotPermitted,
            "device_not_permitted",
            "restart_the_playback",
        ),
    ];
    for (kind, kind_spelled, recovery_spelled) in spelled {
        let diagnostic = DiagnosticOnTheWire::of(
            kind,
            DiagnosticPlaceOnTheWire::Stream,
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
        "recovery": "restart_the_playback",
    }))
    .unwrap();
    assert_eq!(read.kind, DiagnosticKindOnTheWire::Other);
    assert_eq!(read.words, "setup failed: no camera");
    assert_eq!(
        read.recovery,
        DiagnosticRecoveryOnTheWire::RestartThePlayback
    );
}
