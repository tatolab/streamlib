// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::core::context::{GpuTimeOfAPass, PassListGpuTimes};
use crate::core::descriptors::{ImageStreamFacts, PinType, ResolvedPin};
use crate::core::graph::{
    GraphEdgeWithComponents, InputLinkPortRef, LinkState, LinkStateComponent,
    LossCountsOfPortsInThisProcess, NodeLossCounts, NodeTimingsReportedInThisProcess,
    ObservableNodeState, OutputLinkPortRef, PortInfo,
};
use crate::core::media_clock::MediaClock;
use crate::core::nodes::NodeState;
use crate::core::performance_recording::tests::KeepsNothing;
use crate::core::test_support::{add_mock_input_only, add_mock_output_only};
use crate::iceoryx2::DroppedBagCountsByInboundLink;

/// Two running nodes and the wired link between them, beside the state of the one read from.
fn two_running_nodes_and_their_link() -> (Graph, NodeRunId, Arc<ObservableNodeState>) {
    let mut graph = Graph::new();
    let source: NodeRunId = add_mock_output_only(&mut graph).into();
    let sink: NodeRunId = add_mock_input_only(&mut graph).into();
    let [state, _] = [&source, &sink].map(|node| {
        let state = StateComponent::new(NodeState::Running);
        let inner = state.clone_inner();
        let node = graph.traversal_mut().v(node).first_mut();
        node.expect("the node is held").insert(state);
        inner
    });
    graph
        .traversal_mut()
        .add_e(
            OutputLinkPortRef::new(&source, "out1"),
            InputLinkPortRef::new(&sink, "in2"),
        )
        .first()
        .expect("the two connect");
    the_link_comes_to(&mut graph, LinkState::Wired);
    (graph, source, state)
}

fn the_node_is_measured_by(graph: &mut Graph, node: &NodeRunId, metrics: NodeMetrics) {
    let node = graph.traversal_mut().v(node).first_mut();
    node.expect("the node is held").insert(metrics);
}

fn the_link_comes_to(graph: &mut Graph, state: LinkState) {
    let link = graph.traversal_mut().e(()).first_mut();
    link.expect("the link is held")
        .insert(LinkStateComponent(state));
}

/// Mental-revert: leave any of these out, and a window shows what it read first until its next
/// unrelated change.
#[test]
fn each_thing_a_node_reports_and_each_link_state_makes_a_difference() {
    let (mut graph, source, state) = two_running_nodes_and_their_link();
    let timings = Arc::<NodeTimingsReportedInThisProcess>::default();
    the_node_is_measured_by(
        &mut graph,
        &source,
        NodeMetrics {
            timings_reported_in_this_process: Some(Arc::clone(&timings)),
            ..NodeMetrics::default()
        },
    );
    let mut last_seen = NodeReportsAndLinkStates::read_off(&graph);
    let mut is_told = |graph: &Graph| {
        let seen = NodeReportsAndLinkStates::read_off(graph);
        let differs = seen != last_seen;
        last_seen = seen;
        differs
    };
    assert!(!is_told(&graph), "nothing changed");

    state.note_that_process_raised(|| "ValueError: every must be odd".to_owned());
    assert!(is_told(&graph), "a raise");
    state.note_that_process_ran_cleanly();
    assert!(is_told(&graph), "the end of a raise");
    state.note_why_the_node_is_not_ready(Some("`riv_path` is not set".to_owned()));
    assert!(is_told(&graph), "a node that is not ready");
    for path in ["/World/Chair", "/World/Armchair"] {
        let row = serde_json::from_value(serde_json::json!({ "path": path, "kind": "Mesh" }));
        state.note_the_contents_of_the_node(Some(vec![row.unwrap()].into()));
        assert!(is_told(&graph), "a node that holds {path}");
    }
    state
        .note_the_background_work_of_the_node(|work| work.report_under_way("fetch", Some(0.5)))
        .unwrap();
    assert!(is_told(&graph), "work in the background");
    let node = graph.traversal().v(&source).first();
    let node = node.expect("the node is held");
    let pin_type = PinType::Texture {
        pixel_formats: Vec::new(),
    };
    let video = PortInfo::declared_by_no_node_type(
        "out1",
        Some(ResolvedPin {
            flow: pin_type.default_flow(),
            pin_type,
        }),
    );
    let carried = node.stream_facts_of_output_ports();
    carried.take_the_pin_types_declared_by(&[video], None);
    carried
        .replace_facts_of("out1", ImageStreamFacts::default().into())
        .expect("the output carries video");
    assert!(is_told(&graph), "what an output carries");
    let ended_at_ns = MediaClock::now().as_nanos() as u64;
    let a_step_takes = |name, milliseconds| {
        timings
            .blocks_and_values
            .add_a_time_the_node_reports(name, milliseconds, ended_at_ns, &KeepsNothing)
            .unwrap();
    };
    a_step_takes("resize", 2.0);
    assert!(is_told(&graph), "the first time of a step");
    a_step_takes("resize", 9.0);
    assert!(!is_told(&graph), "a later time of the step");
    the_link_comes_to(&mut graph, LinkState::Error);
    assert!(is_told(&graph), "a link whose wiring failed");
    assert!(!is_told(&graph), "nothing changed since");
}

/// Mental-revert: count a drop as a change, and a project that falls behind has every window read
/// its whole graph twice a second.
#[test]
fn a_nodes_counts_and_times_make_no_difference() {
    let (mut graph, source, _) = two_running_nodes_and_their_link();
    let before = NodeReportsAndLinkStates::read_off(&graph);

    let lost = Arc::<DroppedBagCountsByInboundLink>::default();
    lost.counter_for_inbound_link("L-behind")
        .record_dropped_bags(7);
    let metrics = NodeMetrics {
        loss_counts: NodeLossCounts::CountedByPortsInThisProcess(LossCountsOfPortsInThisProcess {
            dropped_bag_counts_by_inbound_link: lost,
            ..Default::default()
        }),
        ..NodeMetrics::default()
    };
    metrics.graphics_time.note_a_completed_list(
        None,
        &PassListGpuTimes {
            gpu_time_of_each_pass: Some(vec![GpuTimeOfAPass {
                place: 0,
                name: "shadow".to_owned(),
                time: Duration::from_millis(2),
            }]),
            gpu_execution: Some(Duration::from_millis(2)),
        },
    );
    the_node_is_measured_by(&mut graph, &source, metrics);

    assert_eq!(NodeReportsAndLinkStates::read_off(&graph), before);
}
