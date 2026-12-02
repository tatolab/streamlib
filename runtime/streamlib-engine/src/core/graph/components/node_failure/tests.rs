// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// No cause of a node's failure asks for its playback to be restarted: each says to fix the
/// code, change an input, fix a link, wait while the runtime retries, or, for a capture
/// device whose access was never asked for, close and open the project, which asks.
///
/// Mental-revert: a cause whose kind keeps `restart_the_playback` fails here by name.
#[test]
fn no_cause_of_a_nodes_failure_asks_for_its_playback_to_be_restarted() {
    for cause in NodeFailureCause::EVERY {
        let recovery = cause.on_the_wire().recovery();
        assert!(
            matches!(
                recovery,
                DiagnosticRecoveryOnTheWire::FixTheCode
                    | DiagnosticRecoveryOnTheWire::ChangeAnInput
                    | DiagnosticRecoveryOnTheWire::FixTheLink
                    | DiagnosticRecoveryOnTheWire::WaitWhileTheRuntimeRetries
                    | DiagnosticRecoveryOnTheWire::CloseAndOpenTheProject
            ),
            "{cause:?} takes {recovery:?}"
        );
    }
}

/// The runtime retries exactly the causes outside the graph: a helper process that stopped
/// answering or could not be started again, and a device that refused or a device list the
/// system could not read. A helper process that keeps dying soon after its start waits for its
/// code, and a port left without its device stream's format waits for a change of its
/// declaration or its links.
#[test]
fn the_runtime_retries_the_causes_outside_the_graph() {
    let retried: Vec<NodeFailureCause> = NodeFailureCause::EVERY
        .into_iter()
        .filter(|cause| cause.is_retried_by_the_runtime())
        .collect();
    assert_eq!(
        retried,
        vec![
            NodeFailureCause::HelperProcessStoppedAnswering,
            NodeFailureCause::HelperProcessNotRestarted,
            NodeFailureCause::DeviceRefused(WhyTheDeviceRefused::Missing),
            NodeFailureCause::DeviceRefused(WhyTheDeviceRefused::Busy),
            NodeFailureCause::DeviceRefused(WhyTheDeviceRefused::NotPermitted),
            NodeFailureCause::DeviceRefused(WhyTheDeviceRefused::ListNotRead),
        ]
    );
}
