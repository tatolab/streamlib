// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    DiagnosticKindOnTheWire, DiagnosticPlaceOnTheWire, DiagnosticRecoveryOnTheWire,
    NodeHealthOnTheWire,
};

use super::*;
use crate::core::graph::{BuildsOfItsComputedValues, ObservableNodeState};
use crate::core::nodes::NodeState;

fn report(
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    builds: Vec<ComputedValueBuildsOnTheEscalateWire>,
) {
    let answer = handle_set_computed_value_builds(
        what_the_node_reaches,
        "r-1".to_string(),
        EscalateRequestSetComputedValueBuilds {
            builds,
            request_id: "r-1".to_string(),
        },
    );
    assert!(matches!(answer, EscalateResponse::Ok(_)), "{answer:?}");
}

fn the_scene(
    has_a_value: bool,
    latest_build_failed: Option<ComputedValueBuildFailureOnTheEscalateWire>,
) -> ComputedValueBuildsOnTheEscalateWire {
    ComputedValueBuildsOnTheEscalateWire {
        declared: "`open_the_scene` declared at nodes/rive_source.py:131".to_string(),
        has_a_value,
        building_again: false,
        latest_build_failed,
    }
}

/// Mental-revert: leave the helper's report out of the node's health, and a node function in
/// a helper whose first build raised shows healthy while it publishes nothing.
#[test]
fn a_helper_reporting_a_raised_build_shows_the_node_raising_by_its_own_kind() {
    let what_the_node_reaches = WhatAHelperPlacedNodeReaches::default();
    let state = ObservableNodeState::new(NodeState::Running);
    state.read_the_builds_of_its_computed_values_from(
        BuildsOfItsComputedValues::AsItsHelperReports(Arc::clone(
            &what_the_node_reaches.computed_value_builds_its_helper_reports,
        )),
    );
    let place = DiagnosticPlaceOnTheWire::Project;
    assert_eq!(
        state.the_health_of_the_node(&place),
        (NodeHealthOnTheWire::Healthy, Vec::new())
    );

    report(
        &what_the_node_reaches,
        vec![the_scene(
            false,
            Some(ComputedValueBuildFailureOnTheEscalateWire::Raised {
                why: "RiveFileNotNamed: `riv_path` is not set".to_string(),
            }),
        )],
    );
    let (health, diagnostics) = state.the_health_of_the_node(&place);
    assert_eq!(health, NodeHealthOnTheWire::Raising);
    let [failed] = diagnostics.try_into().expect("one diagnostic");
    assert_eq!(
        failed.kind,
        DiagnosticKindOnTheWire::ComputedValueBuildFailed
    );
    assert_eq!(
        failed.words,
        "the build of its computed value `open_the_scene` declared at \
         nodes/rive_source.py:131 failed: RiveFileNotNamed: `riv_path` is not set; the node \
         runs no frame until every computed value has one"
    );

    report(&what_the_node_reaches, vec![the_scene(false, None)]);
    let (health, diagnostics) = state.the_health_of_the_node(&place);
    assert_eq!(health, NodeHealthOnTheWire::NotReady);
    assert_eq!(
        diagnostics.iter().map(|d| d.kind).collect::<Vec<_>>(),
        [DiagnosticKindOnTheWire::ComputedValueNotYetBuilt]
    );

    report(&what_the_node_reaches, vec![the_scene(true, None)]);
    assert_eq!(
        state.the_health_of_the_node(&place),
        (NodeHealthOnTheWire::Healthy, Vec::new())
    );
}

/// Mental-revert: map either panicked kind off the wire to a raised build, and the node shows
/// `ComputedValueBuildFailed` with "failed:", unlike the same node run in the host.
#[test]
fn a_helper_reporting_a_panicked_build_words_it_as_the_host_does() {
    let what_the_node_reaches = WhatAHelperPlacedNodeReaches::default();
    let state = ObservableNodeState::new(NodeState::Running);
    state.read_the_builds_of_its_computed_values_from(
        BuildsOfItsComputedValues::AsItsHelperReports(Arc::clone(
            &what_the_node_reaches.computed_value_builds_its_helper_reports,
        )),
    );
    let place = DiagnosticPlaceOnTheWire::Project;

    for (failed, kind, words) in [
        (
            ComputedValueBuildFailureOnTheEscalateWire::Panicked {
                why: "the device is gone".to_string(),
            },
            DiagnosticKindOnTheWire::ComputedValueBuildPanicked,
            "panicked: the device is gone;",
        ),
        (
            ComputedValueBuildFailureOnTheEscalateWire::ComparisonPanicked {
                why: "__eq__ is gone".to_string(),
            },
            DiagnosticKindOnTheWire::ComputedValueComparisonPanicked,
            "panicked: __eq__ is gone;",
        ),
    ] {
        report(&what_the_node_reaches, vec![the_scene(true, Some(failed))]);
        let (_, diagnostics) = state.the_health_of_the_node(&place);
        let [shown] = diagnostics.try_into().expect("one diagnostic");
        assert_eq!(shown.kind, kind);
        assert!(shown.words.contains(words), "{}", shown.words);
        assert!(!shown.words.contains("it panicked"), "{}", shown.words);
    }
}

/// Each device refusal a helper reports a build failed for shows the node raising by the
/// device's own kind, in the words the build raised.
///
/// Mental-revert: map a device's refusal off the wire to a raised build, and a camera another
/// program holds shows as `computed_value_build_failed`.
#[test]
fn a_helper_reporting_a_build_its_device_refused_shows_the_devices_own_kind() {
    for (failed, kind) in [
        (
            ComputedValueBuildFailureOnTheEscalateWire::DeviceMissing {
                why: "no camera found".to_string(),
            },
            DiagnosticKindOnTheWire::DeviceMissing,
        ),
        (
            ComputedValueBuildFailureOnTheEscalateWire::DeviceBusy {
                why: "/dev/video0 is busy".to_string(),
            },
            DiagnosticKindOnTheWire::DeviceBusy,
        ),
        (
            ComputedValueBuildFailureOnTheEscalateWire::DeviceNotPermitted {
                why: "Camera access is denied".to_string(),
            },
            DiagnosticKindOnTheWire::DeviceNotPermitted,
        ),
        (
            ComputedValueBuildFailureOnTheEscalateWire::DeviceListNotRead {
                why: "CoreAudio could not list this Mac's audio devices".to_string(),
            },
            DiagnosticKindOnTheWire::DeviceListNotRead,
        ),
    ] {
        let what_the_node_reaches = WhatAHelperPlacedNodeReaches::default();
        let state = ObservableNodeState::new(NodeState::Running);
        state.read_the_builds_of_its_computed_values_from(
            BuildsOfItsComputedValues::AsItsHelperReports(Arc::clone(
                &what_the_node_reaches.computed_value_builds_its_helper_reports,
            )),
        );
        report(&what_the_node_reaches, vec![the_scene(false, Some(failed))]);
        let (health, diagnostics) =
            state.the_health_of_the_node(&DiagnosticPlaceOnTheWire::Project);
        assert_eq!(health, NodeHealthOnTheWire::Raising);
        let [refused] = diagnostics.try_into().expect("one diagnostic");
        assert_eq!(refused.kind, kind);
    }
}

/// A helper reporting a value whose device stream the runtime ended shows the node raising by
/// that kind of its own, retried by the runtime, in words that name what failed and say its
/// device still serves it, rather than as a device's refusal.
///
/// Mental-revert: map it off the wire to a device's refusal, and a microphone that is still
/// plugged in shows as missing; map it to a raised build, and the person is told to change an
/// input that has nothing to do with it.
#[test]
fn a_helper_reporting_a_project_the_runtime_ended_shows_the_node_failed_by_that_kind() {
    let what_the_node_reaches = WhatAHelperPlacedNodeReaches::default();
    let state = ObservableNodeState::new(NodeState::Running);
    state.read_the_builds_of_its_computed_values_from(
        BuildsOfItsComputedValues::AsItsHelperReports(Arc::clone(
            &what_the_node_reaches.computed_value_builds_its_helper_reports,
        )),
    );
    report(
        &what_the_node_reaches,
        vec![ComputedValueBuildsOnTheEscalateWire {
            declared: "`open_the_microphone` declared at microphone.py:92".to_string(),
            has_a_value: true,
            building_again: false,
            latest_build_failed: Some(
                ComputedValueBuildFailureOnTheEscalateWire::DeviceStreamEndedByTheRuntime {
                    why: "the capture's block hand-off panicked".to_string(),
                },
            ),
        }],
    );
    let (health, diagnostics) = state.the_health_of_the_node(&DiagnosticPlaceOnTheWire::Project);
    assert_eq!(health, NodeHealthOnTheWire::Raising);
    let [ended] = diagnostics.try_into().expect("one diagnostic");
    assert_eq!(
        ended.kind,
        DiagnosticKindOnTheWire::DeviceStreamEndedByTheRuntime
    );
    assert_eq!(
        ended.recovery,
        DiagnosticRecoveryOnTheWire::WaitWhileTheRuntimeRetries
    );
    assert_eq!(
        ended.words,
        "the runtime ended the device stream its computed value `open_the_microphone` declared \
         at microphone.py:92 held, its device still serving it: the capture's block hand-off \
         panicked; the node runs on its previous value"
    );
}
