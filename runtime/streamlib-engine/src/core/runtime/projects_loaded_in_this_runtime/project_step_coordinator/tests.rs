// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeSet;

use super::*;
#[cfg(target_os = "linux")]
use crate::core::graph::StateComponent;
use crate::core::graph::{
    GraphEdgeWithComponents, GraphNodeWithComponents, HowItRunsOnTheBeat, LinkState,
    LinkStateComponent, NodeMetrics, StepProgressOfOneNode, StepProgressOfOneNodeComponent,
    StepProgressReadingOfOneNode,
};
#[cfg(target_os = "linux")]
use crate::core::nodes::NodeState;
#[cfg(target_os = "linux")]
use crate::vulkan::rhi::device::device_loss::loss_faked_under_test::with_the_gpu_lost_on_this_thread;

fn a_node(step_progress: StepProgressReadingOfOneNode) -> StepLedgerEntryOfOneNode {
    StepLedgerEntryOfOneNode {
        display_name: "node".to_owned(),
        step_progress,
        has_failed: false,
        is_restarting_its_helper_inside_the_barrier: false,
    }
}

fn a_reading(
    nodes: impl IntoIterator<Item = StepProgressReadingOfOneNode>,
    links: impl IntoIterator<Item = StepLedgerEntryOfOneLink>,
) -> StepLedgerReading {
    StepLedgerReading {
        nodes_by_node_run_id: nodes
            .into_iter()
            .enumerate()
            .map(|(index, progress)| (format!("p{index}"), a_node(progress)))
            .collect(),
        links_by_link_id: links
            .into_iter()
            .enumerate()
            .map(|(index, link)| (format!("l{index}"), link))
            .collect(),
        link_ids_off_the_balance: BTreeSet::new(),
    }
}

const A_CONTINUOUS_NODE_THAT_FINISHED_STEP_0: StepProgressReadingOfOneNode =
    StepProgressReadingOfOneNode {
        finishes_every_step: true,
        steps_finished: 1,
        callbacks_in_flight: 0,
        panicked_mid_callback: false,
        stands_outside_the_step_barrier: false,
        waits_at_depth: 0,
        how_it_runs_on_the_beat: HowItRunsOnTheBeat::OffIt,
    };

const A_REACTIVE_NODE_IN_A_CALLBACK: StepProgressReadingOfOneNode = StepProgressReadingOfOneNode {
    finishes_every_step: false,
    steps_finished: 0,
    callbacks_in_flight: 1,
    panicked_mid_callback: false,
    stands_outside_the_step_barrier: false,
    waits_at_depth: 0,
    how_it_runs_on_the_beat: HowItRunsOnTheBeat::OffIt,
};

const AN_IDLE_REACTIVE_NODE: StepProgressReadingOfOneNode = StepProgressReadingOfOneNode {
    finishes_every_step: false,
    steps_finished: 0,
    callbacks_in_flight: 0,
    panicked_mid_callback: false,
    stands_outside_the_step_barrier: false,
    waits_at_depth: 0,
    how_it_runs_on_the_beat: HowItRunsOnTheBeat::OffIt,
};

fn a_link(written_bags: u64, taken_bags: u64, dropped_bags: u64) -> StepLedgerEntryOfOneLink {
    StepLedgerEntryOfOneLink {
        written_bags,
        taken_bags,
        dropped_bags,
        is_wired: true,
        destination_is_restarting_its_helper: false,
    }
}

#[test]
fn a_step_closes_once_every_node_is_idle_and_every_bag_is_taken_or_lost() {
    let reading = a_reading(
        [
            A_CONTINUOUS_NODE_THAT_FINISHED_STEP_0,
            AN_IDLE_REACTIVE_NODE,
        ],
        [a_link(3, 2, 1)],
    );
    assert!(reading.lets_the_step_close(0, &StepLedgerLinkBaselines::default()));
    assert!(!reading.lets_the_step_close(1, &StepLedgerLinkBaselines::default()));
}

#[test]
fn a_bag_still_in_flight_holds_the_step_open() {
    let reading = a_reading(
        [
            A_CONTINUOUS_NODE_THAT_FINISHED_STEP_0,
            AN_IDLE_REACTIVE_NODE,
        ],
        [a_link(3, 2, 0)],
    );
    assert!(!reading.lets_the_step_close(0, &StepLedgerLinkBaselines::default()));
}

#[test]
fn a_node_mid_callback_holds_the_step_open_though_it_took_its_bag() {
    let reading = a_reading(
        [
            A_CONTINUOUS_NODE_THAT_FINISHED_STEP_0,
            A_REACTIVE_NODE_IN_A_CALLBACK,
        ],
        [a_link(1, 1, 0)],
    );
    assert!(!reading.lets_the_step_close(0, &StepLedgerLinkBaselines::default()));
}

#[test]
fn a_continuous_node_that_has_not_finished_the_step_holds_it_open() {
    let reading = a_reading(
        [StepProgressReadingOfOneNode {
            finishes_every_step: true,
            steps_finished: 0,
            callbacks_in_flight: 0,
            panicked_mid_callback: false,
            stands_outside_the_step_barrier: false,
            waits_at_depth: 0,
            how_it_runs_on_the_beat: HowItRunsOnTheBeat::OffIt,
        }],
        [],
    );
    assert!(!reading.lets_the_step_close(0, &StepLedgerLinkBaselines::default()));
}

#[test]
fn bags_written_before_a_link_was_wired_never_hold_a_step_open() {
    let mut baselines = StepLedgerLinkBaselines::default();
    baselines.follow_the_links_in(&a_reading(
        [],
        [StepLedgerEntryOfOneLink {
            is_wired: false,
            ..a_link(3, 0, 0)
        }],
    ));
    baselines.follow_the_links_in(&a_reading([], [a_link(5, 0, 0)]));
    assert!(
        a_reading([AN_IDLE_REACTIVE_NODE], [a_link(5, 2, 0)]).lets_the_step_close(0, &baselines)
    );
    assert!(
        !a_reading([AN_IDLE_REACTIVE_NODE], [a_link(6, 2, 0)]).lets_the_step_close(0, &baselines)
    );
}

#[test]
fn bags_queued_while_a_link_was_off_the_balance_hold_the_step_open_once_it_is_back() {
    let mut baselines = StepLedgerLinkBaselines::default();
    baselines.follow_the_links_in(&a_reading([], [a_link(2, 2, 0)]));
    let mut off_the_balance_meanwhile = a_reading([], []);
    off_the_balance_meanwhile
        .link_ids_off_the_balance
        .insert("l0".to_owned());
    baselines.follow_the_links_in(&off_the_balance_meanwhile);
    let back_with_a_backlog_and_a_new_bag = a_reading([AN_IDLE_REACTIVE_NODE], [a_link(6, 3, 0)]);
    baselines.follow_the_links_in(&back_with_a_backlog_and_a_new_bag);
    assert!(!back_with_a_backlog_and_a_new_bag.lets_the_step_close(0, &baselines));
    assert!(
        a_reading([AN_IDLE_REACTIVE_NODE], [a_link(6, 6, 0)]).lets_the_step_close(0, &baselines)
    );
}

#[test]
fn a_node_restarting_its_helper_holds_the_step_open() {
    let mut reading = a_reading([AN_IDLE_REACTIVE_NODE], []);
    reading
        .nodes_by_node_run_id
        .values_mut()
        .for_each(|node| node.is_restarting_its_helper_inside_the_barrier = true);
    assert!(!reading.lets_the_step_close(0, &StepLedgerLinkBaselines::default()));
}

#[test]
fn bags_a_restarted_helper_never_read_never_hold_a_step_open() {
    let mut baselines = StepLedgerLinkBaselines::default();
    baselines.follow_the_links_in(&a_reading([], [a_link(2, 0, 0)]));
    let one_left_unread_by_a_helper_that_died =
        a_reading([AN_IDLE_REACTIVE_NODE], [a_link(4, 1, 0)]);
    baselines.follow_the_links_in(&one_left_unread_by_a_helper_that_died);
    assert!(!one_left_unread_by_a_helper_that_died.lets_the_step_close(0, &baselines));

    let mut its_helper_restarting = a_link(4, 1, 0);
    its_helper_restarting.destination_is_restarting_its_helper = true;
    baselines.follow_the_links_in(&a_reading([AN_IDLE_REACTIVE_NODE], [its_helper_restarting]));
    let after_the_restart = a_reading([AN_IDLE_REACTIVE_NODE], [a_link(4, 1, 0)]);
    baselines.follow_the_links_in(&after_the_restart);
    assert!(after_the_restart.lets_the_step_close(0, &baselines));

    let with_a_new_bag = a_reading([AN_IDLE_REACTIVE_NODE], [a_link(5, 1, 0)]);
    baselines.follow_the_links_in(&with_a_new_bag);
    assert!(!with_a_new_bag.lets_the_step_close(0, &baselines));
}

#[test]
fn a_bag_queued_for_a_restarted_helper_and_taken_lowers_the_baseline() {
    let mut baselines = StepLedgerLinkBaselines::default();
    let mut its_helper_restarting = a_link(4, 1, 0);
    its_helper_restarting.destination_is_restarting_its_helper = true;
    baselines.follow_the_links_in(&a_reading([], [its_helper_restarting]));
    baselines.follow_the_links_in(&a_reading([], [a_link(4, 2, 0)]));

    let one_left_unread_a_step_later = a_reading([AN_IDLE_REACTIVE_NODE], [a_link(5, 2, 0)]);
    baselines.follow_the_links_in(&one_left_unread_a_step_later);
    assert!(!one_left_unread_a_step_later.lets_the_step_close(0, &baselines));
}

#[test]
fn a_link_gone_from_the_graph_takes_its_baseline_with_it() {
    let mut baselines = StepLedgerLinkBaselines::default();
    baselines.follow_the_links_in(&a_reading([], [a_link(5, 0, 0)]));
    baselines.follow_the_links_in(&a_reading([], []));
    assert_eq!(baselines.bags_in_flight_when_first_seen("l0"), 0);
}

#[test]
fn a_node_that_panicked_mid_callback_is_named_as_failed() {
    let reading = a_reading(
        [StepProgressReadingOfOneNode {
            panicked_mid_callback: true,
            ..AN_IDLE_REACTIVE_NODE
        }],
        [],
    );
    assert_eq!(reading.a_failed_node(), Some("node"));
}

#[test]
fn a_failed_node_is_named() {
    let mut reading = a_reading([AN_IDLE_REACTIVE_NODE], []);
    assert_eq!(reading.a_failed_node(), None);
    if let Some(node) = reading.nodes_by_node_run_id.values_mut().next() {
        node.has_failed = true;
    }
    assert_eq!(reading.a_failed_node(), Some("node"));
}

/// A continuous node feeding a windowed port of a reactive node, the
/// continuous node having finished step 0, and what the test may note of them.
struct AContinuousNodeFeedingAWindowedPort {
    graph: Graph,
    follower_node_run_id: crate::core::graph::NodeRunId,
    follower: Arc<StepProgressOfOneNode>,
    bags_written_by_the_source: Arc<crate::iceoryx2::BagCountsByOutputPort>,
    window_link_id: String,
}

fn a_continuous_node_that_finished_step_0_feeding_a_windowed_port()
-> AContinuousNodeFeedingAWindowedPort {
    use crate::core::compiler::compiler_ops::function_node_island::tests::{
        a_graph_resolving_these_function_node_types, add_a_node, link,
    };
    use crate::core::graph::{LossCountsOfPortsInThisProcess, NodeLossCounts};
    use crate::core::test_support::{MockNode, MockOutputOnlyNode};

    let mut graph = a_graph_resolving_these_function_node_types([]);
    let source = add_a_node(
        &mut graph,
        MockOutputOnlyNode::node_class_import_path().as_str(),
        serde_json::Value::Null,
    );
    let follower = add_a_node(
        &mut graph,
        MockNode::node_class_import_path().as_str(),
        serde_json::Value::Null,
    );
    let window_link = link(&mut graph, (&source, "out1"), (&follower, "in1"));
    graph
        .traversal_mut()
        .e(&window_link)
        .first_mut()
        .unwrap()
        .insert(LinkStateComponent(LinkState::Wired));
    let window_link_id = window_link.to_string();

    let source_step_progress = Arc::new(StepProgressOfOneNode::default());
    source_step_progress.note_it_finishes_every_step();
    source_step_progress.note_step_finished(0);
    let source_counts = LossCountsOfPortsInThisProcess::default();
    let bags_written_by_the_source = Arc::clone(&source_counts.bag_counts_by_output_port);

    let follower_step_progress = Arc::new(StepProgressOfOneNode::default());
    follower_step_progress.note_how_it_runs(&crate::core::execution::ProcessExecution::Reactive);
    let follower_counts = LossCountsOfPortsInThisProcess::default();
    follower_counts
        .dropped_bag_counts_by_inbound_link
        .counter_for_inbound_link(&window_link_id);
    follower_counts
        .discarded_sample_counts_by_inbound_link
        .counter_for_inbound_link(&window_link_id);

    for (node_id, step_progress, counts) in [
        (&source, &source_step_progress, source_counts),
        (&follower, &follower_step_progress, follower_counts),
    ] {
        let traversal = graph.traversal_mut();
        let nodes = traversal.v(node_id);
        let node = nodes.first_mut().unwrap();
        node.insert_component_without_rendering_it(StepProgressOfOneNodeComponent(Arc::clone(
            step_progress,
        )));
        node.insert(NodeMetrics {
            loss_counts: NodeLossCounts::CountedByPortsInThisProcess(counts),
            loss_counts_noted: true,
            ..NodeMetrics::default()
        });
    }
    AContinuousNodeFeedingAWindowedPort {
        graph,
        follower_node_run_id: follower,
        follower: follower_step_progress,
        bags_written_by_the_source,
        window_link_id,
    }
}

#[test]
fn a_window_reaching_a_follower_before_it_notes_it_follows_the_steps_holds_the_step_open() {
    let AContinuousNodeFeedingAWindowedPort {
        graph,
        follower,
        bags_written_by_the_source,
        window_link_id,
        ..
    } = a_continuous_node_that_finished_step_0_feeding_a_windowed_port();
    follower.set_beat_inbound_link_ids(Arc::from([window_link_id.clone()]));
    let mut baselines = StepLedgerLinkBaselines::default();
    baselines.follow_the_links_in(&StepLedgerReading::read_off(&graph));

    bags_written_by_the_source
        .counters_for_output_port("out1")
        .record_one_written_bag();
    let held_back_before_it_follows = StepLedgerReading::read_off(&graph);
    baselines.follow_the_links_in(&held_back_before_it_follows);
    assert!(
        held_back_before_it_follows
            .links_by_link_id
            .contains_key(&window_link_id),
        "the window's link stays on the balance until its node notes it follows the steps"
    );
    assert!(
        !held_back_before_it_follows.lets_the_step_close(0, &baselines),
        "a window written in step 0 holds step 0 open while its node has not noted it follows"
    );

    follower.note_whether_it_follows_the_steps(true);
    let following_and_not_finished = StepLedgerReading::read_off(&graph);
    baselines.follow_the_links_in(&following_and_not_finished);
    assert!(
        following_and_not_finished
            .link_ids_off_the_balance
            .contains(&window_link_id)
    );
    assert!(!following_and_not_finished.lets_the_step_close(0, &baselines));
    assert_eq!(
        following_and_not_finished.wave_that_may_open(0, &baselines),
        Some(0),
        "the follower's wave opens once it follows the steps, so it takes the window in step 0"
    );

    follower.note_step_finished(0);
    let finished = StepLedgerReading::read_off(&graph);
    baselines.follow_the_links_in(&finished);
    assert!(finished.lets_the_step_close(0, &baselines));
}

#[test]
fn a_window_never_holds_a_step_for_a_node_not_told_it_follows_the_beat() {
    let AContinuousNodeFeedingAWindowedPort {
        graph,
        follower,
        bags_written_by_the_source,
        window_link_id,
        ..
    } = a_continuous_node_that_finished_step_0_feeding_a_windowed_port();
    let mut baselines = StepLedgerLinkBaselines::default();
    baselines.follow_the_links_in(&StepLedgerReading::read_off(&graph));
    bags_written_by_the_source
        .counters_for_output_port("out1")
        .record_one_written_bag();

    let never_told = StepLedgerReading::read_off(&graph);
    baselines.follow_the_links_in(&never_told);
    assert!(
        never_told
            .link_ids_off_the_balance
            .contains(&window_link_id)
    );
    assert!(never_told.lets_the_step_close(0, &baselines));

    follower.set_beat_inbound_link_ids(Arc::from([]));
    let told_it_follows_nothing = StepLedgerReading::read_off(&graph);
    baselines.follow_the_links_in(&told_it_follows_nothing);
    assert!(
        told_it_follows_nothing
            .link_ids_off_the_balance
            .contains(&window_link_id)
    );
    assert!(told_it_follows_nothing.lets_the_step_close(0, &baselines));
}

/// The windowed port's node of
/// [`a_continuous_node_that_finished_step_0_feeding_a_windowed_port`] placed in
/// a helper process past its setup command, and what the test may do as that
/// helper and its host.
struct AHelperPlacedNodeWithAWindowedPort {
    graph: Graph,
    link_wiring: Arc<crate::core::nodes::OutOfProcessLinkWiringEnvelope>,
    its_helpers_board_writer: Arc<crate::iceoryx2::HelperProcessLossCountBoardWriter>,
    bags_written_by_the_source: Arc<crate::iceoryx2::BagCountsByOutputPort>,
    window_link_id: String,
    _its_helpers_iceoryx2_node: crate::iceoryx2::Iceoryx2Node,
}

fn a_continuous_node_that_finished_step_0_feeding_a_windowed_port_of_a_helper_placed_node()
-> AHelperPlacedNodeWithAWindowedPort {
    use crate::core::graph::{NodeLossCounts, OutOfProcessLinkWiringComponent};

    let AContinuousNodeFeedingAWindowedPort {
        mut graph,
        follower_node_run_id,
        bags_written_by_the_source,
        window_link_id,
        ..
    } = a_continuous_node_that_finished_step_0_feeding_a_windowed_port();
    let (board, its_helpers_board_writer, its_helpers_iceoryx2_node) =
        crate::iceoryx2::a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let helper_placed = Arc::new(crate::iceoryx2::HelperPlacedNodeLossCounts::default());
    helper_placed
        .assign_inbound_link_slot(&window_link_id, true)
        .expect("the window's link takes a slot");
    helper_placed.hold_the_board_of_this_spawn(board);
    let link_wiring = Arc::new(
        crate::core::nodes::OutOfProcessLinkWiringEnvelope::for_a_far_side_driven_in(
            crate::core::execution::ProcessExecution::Reactive,
        ),
    );
    let traversal = graph.traversal_mut();
    let nodes = traversal.v(&follower_node_run_id);
    let follower = nodes.first_mut().unwrap();
    follower.insert(NodeMetrics {
        loss_counts: NodeLossCounts::CountedInItsHelperProcess(helper_placed),
        loss_counts_noted: true,
        ..NodeMetrics::default()
    });
    follower.insert_component_without_rendering_it(OutOfProcessLinkWiringComponent(Arc::clone(
        &link_wiring,
    )));
    AHelperPlacedNodeWithAWindowedPort {
        graph,
        link_wiring,
        its_helpers_board_writer,
        bags_written_by_the_source,
        window_link_id,
        _its_helpers_iceoryx2_node: its_helpers_iceoryx2_node,
    }
}

fn tell_its_helper_these_beat_inbound_links(
    link_wiring: &crate::core::nodes::OutOfProcessLinkWiringEnvelope,
    beat_inbound_link_ids: &[String],
) {
    super::the_barriers_part_of_the_graph::tell_a_helper_process_its_place_in_each_step(
        "follower",
        link_wiring,
        &crate::core::nodes::PlaceOnTheBeatToldToAFarSide::ItsBeatInboundLinks(Arc::from(
            beat_inbound_link_ids,
        )),
        "its beat inbound links",
    );
}

/// Fail-without-fix: read only the host's word of what a node was told, and a
/// window that fills before the helper notes it follows the steps lets the
/// step close before the helper's node takes it.
#[test]
fn a_window_reaching_a_helper_placed_follower_before_its_helper_notes_it_follows_holds_the_step() {
    let AHelperPlacedNodeWithAWindowedPort {
        graph,
        link_wiring,
        its_helpers_board_writer,
        bags_written_by_the_source,
        window_link_id,
        ..
    } = a_continuous_node_that_finished_step_0_feeding_a_windowed_port_of_a_helper_placed_node();
    link_wiring
        .send_the_setup_command_then_hand_every_later_link_over(
            |_| Ok(()),
            crate::core::test_support::RecordingOutOfProcessFarSideLinkDelivery::default(),
        )
        .expect("the setup command goes out");
    tell_its_helper_these_beat_inbound_links(&link_wiring, std::slice::from_ref(&window_link_id));
    let mut baselines = StepLedgerLinkBaselines::default();
    baselines.follow_the_links_in(&StepLedgerReading::read_off(&graph));

    bags_written_by_the_source
        .counters_for_output_port("out1")
        .record_one_written_bag();
    let held_back_before_it_follows = StepLedgerReading::read_off(&graph);
    baselines.follow_the_links_in(&held_back_before_it_follows);
    assert!(
        held_back_before_it_follows
            .links_by_link_id
            .contains_key(&window_link_id),
        "the window's link stays on the balance until the helper notes its node follows the steps"
    );
    assert!(
        !held_back_before_it_follows.lets_the_step_close(0, &baselines),
        "a window written in step 0 holds step 0 open while the helper has not noted it follows"
    );

    its_helpers_board_writer.note_whether_it_follows_the_steps(true);
    let following_and_not_finished = StepLedgerReading::read_off(&graph);
    baselines.follow_the_links_in(&following_and_not_finished);
    assert!(
        following_and_not_finished
            .link_ids_off_the_balance
            .contains(&window_link_id)
    );
    assert!(!following_and_not_finished.lets_the_step_close(0, &baselines));

    its_helpers_board_writer.note_a_callback_started();
    its_helpers_board_writer.note_a_callback_returned(Some(0));
    let finished = StepLedgerReading::read_off(&graph);
    baselines.follow_the_links_in(&finished);
    assert!(finished.lets_the_step_close(0, &baselines));
}

/// A helper not set up yet, told no beat inbound link, told an empty set, gone,
/// or standing in for one that died and not told again, leaves the window's
/// link off the balance, so a partly filled window never holds a step.
#[test]
fn a_window_never_holds_a_step_for_a_helper_placed_node_whose_helper_took_no_beat_inbound_link() {
    let AHelperPlacedNodeWithAWindowedPort {
        graph,
        link_wiring,
        bags_written_by_the_source,
        window_link_id,
        ..
    } = a_continuous_node_that_finished_step_0_feeding_a_windowed_port_of_a_helper_placed_node();
    let mut baselines = StepLedgerLinkBaselines::default();
    baselines.follow_the_links_in(&StepLedgerReading::read_off(&graph));
    bags_written_by_the_source
        .counters_for_output_port("out1")
        .record_one_written_bag();
    let mut assert_the_window_holds_no_step = |what_its_helper_took: &str| {
        let reading = StepLedgerReading::read_off(&graph);
        baselines.follow_the_links_in(&reading);
        assert!(
            reading.link_ids_off_the_balance.contains(&window_link_id),
            "the window's link is off the balance for a helper that {what_its_helper_took}"
        );
        assert!(
            reading.lets_the_step_close(0, &baselines),
            "no step waits on the window for a helper that {what_its_helper_took}"
        );
    };

    tell_its_helper_these_beat_inbound_links(&link_wiring, std::slice::from_ref(&window_link_id));
    assert_the_window_holds_no_step("was told before its setup command went out");

    link_wiring
        .send_the_setup_command_then_hand_every_later_link_over(
            |_| Ok(()),
            crate::core::test_support::RecordingOutOfProcessFarSideLinkDelivery::default(),
        )
        .expect("the setup command goes out");
    assert_the_window_holds_no_step("was never told its beat inbound links");

    tell_its_helper_these_beat_inbound_links(&link_wiring, &[]);
    assert_the_window_holds_no_step("was told it follows nothing");

    tell_its_helper_these_beat_inbound_links(&link_wiring, std::slice::from_ref(&window_link_id));
    link_wiring.reopen_for_a_new_far_side_in_place_of_one_that_died();
    link_wiring
        .send_the_setup_command_then_hand_every_later_link_over(
            |_| Ok(()),
            crate::core::test_support::RecordingOutOfProcessFarSideLinkDelivery::default(),
        )
        .expect("the new helper's setup command goes out");
    assert_the_window_holds_no_step("stands in for one that died and was not told again");

    tell_its_helper_these_beat_inbound_links(&link_wiring, std::slice::from_ref(&window_link_id));
    link_wiring.refuse_every_later_link_because_the_far_side_is_gone("it died".to_string());
    assert_the_window_holds_no_step("is gone");
}

/// A project on a real clock, whose node submits one frame that hangs and then nothing more,
/// fails the node: its step coordinator, which opens no step, still reads each node's frames.
///
/// Fail-without-fix: with the frames read only as a step opens, the node is never told.
#[cfg(target_os = "linux")]
#[test]
fn a_hung_frame_of_a_quiet_node_on_a_real_clock_fails_the_node() {
    use crate::core::context::{GraphicsFrameAdmission, NextBatchCompletionReadUnderTest};

    let project_directory =
        crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = crate::core::runtime::Runner::new().expect("Runner::new");
    let (project, gpu) = a_started_project(&runner, project_directory.path());

    let (tell, told) = crossbeam_channel::unbounded::<String>();
    let budget = gpu.graphics_frames_in_flight_budget();
    let node = budget.count_the_frames_of_a_new_node(Box::new(move |reason| {
        let _ = tell.send(reason);
    }));
    let GraphicsFrameAdmission::Admitted(frame) = budget
        .admit(
            &gpu,
            &node,
            0,
            crate::core::context::AFramePastTheBudget::IsDropped,
        )
        .expect("the frame is admitted")
    else {
        panic!("a node's first frame is within its budget");
    };
    gpu.have_the_next_batch_completion_read_find(
        NextBatchCompletionReadUnderTest::FindsItsQueueValueNotReachedRunningFor(
            gpu.longest_a_wait_on_a_batchs_submission() * 2,
        ),
    );
    frame.note_the_submission(Default::default(), Vec::new());

    let reason = told
        .recv_timeout(Duration::from_secs(5))
        .expect("the step coordinator fails the node, which sends nothing more");
    assert!(
        reason.contains("frame 0") && reason.contains("taken for hung"),
        "{reason}"
    );
    assert!(
        !project.this_projects_shutdown_escalation().is_requested(),
        "a hung frame fails its node and is no lost GPU"
    );
    project.stop().expect("the project stops");
}

/// A started project holding no node, in a directory of its own, and its view of the GPU.
#[cfg(target_os = "linux")]
fn a_started_project(
    runner: &crate::core::runtime::Runner,
    project_directory: &std::path::Path,
) -> (Arc<LoadedProjectInThisRuntime>, GpuContext) {
    use crate::core::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;

    let project = runner
        .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
            project_directory,
            "main",
        ))
        .expect("an empty project loads");
    project.start().expect("the project starts");
    let gpu = project
        .runtime_context
        .lock()
        .as_ref()
        .expect("a started project holds its context")
        .gpu
        .clone();
    (project, gpu)
}

/// Run the step barrier of `project` on this thread, which finds the GPU lost.
#[cfg(target_os = "linux")]
fn run_its_step_barrier_with_the_gpu_lost(
    project: &Arc<LoadedProjectInThisRuntime>,
    gpu: &GpuContext,
    clock: &ProjectClock,
) {
    let (_stop_requested, stop_request_arrival) = crossbeam_channel::bounded(1);
    with_the_gpu_lost_on_this_thread(|| {
        run_the_step_barrier(&Arc::downgrade(project), clock, gpu, &stop_request_arrival);
    });
}

/// On the lost GPU every node of the project that works on it is failed, one that only computes as
/// one that draws, each naming the GPU and before the shutdown is asked for, with one error logged;
/// a node that asked for no GPU is left as it is.
///
/// Fail-without-fix: fail only the nodes whose drawn frames are counted, or ask for the shutdown
/// first, and the project ends with nothing showing why.
#[cfg(target_os = "linux")]
#[test]
fn the_lost_gpu_fails_every_gpu_node_then_shuts_the_project_down() {
    let project_directory =
        crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode()
            .expect("a project directory");
    let runner = crate::core::runtime::Runner::new().expect("Runner::new");
    let (project, gpu) = a_started_project(&runner, project_directory.path());
    let [only_computes, asks_for_no_gpu] = {
        let mut graph = project.compiler.graph_lock().write();
        [(); 2].map(|()| {
            let node_run_id = crate::core::test_support::add_mock_output_only(&mut graph);
            let state = graph
                .traversal()
                .v(node_run_id.as_str())
                .first()
                .and_then(|node| node.get::<StateComponent>())
                .expect("an added node has a state")
                .clone_inner();
            state.transition_to(NodeState::Running);
            state
        })
    };
    only_computes.whether_it_works_on_the_gpu().note_it_does();

    let (tell, told) = crossbeam_channel::unbounded();
    let as_the_error_is_logged = {
        let (project, only_computes) = (Arc::clone(&project), Arc::clone(&only_computes));
        move || {
            let _ = tell.send((
                only_computes.current(),
                project.this_projects_shutdown_escalation().is_requested(),
            ));
        }
    };
    let clock = ProjectClock::starting_now(crate::core::context::ProjectClockSpec::real());
    let ((), errors) =
        crate::core::test_support::CapturedTracingEvents::errors_captured_while_telling(
            as_the_error_is_logged,
            || run_its_step_barrier_with_the_gpu_lost(&project, &gpu, &clock),
        );

    let names_the_lost_gpu = |said: &str| {
        said.contains(&gpu.device().inner.name()) && said.contains("is lost (VK_ERROR_DEVICE_LOST)")
    };
    assert!(
        matches!(errors.as_slice(), [error] if names_the_lost_gpu(error)),
        "{errors:?}"
    );
    assert_eq!(
        told.try_recv(),
        Ok((NodeState::Error, false)),
        "the node was not failed before the shutdown was asked for"
    );
    let reason = only_computes.failure_reason().expect("why it failed");
    assert!(names_the_lost_gpu(&reason), "{reason}");
    assert_eq!(asks_for_no_gpu.failure_reason(), None);
    assert!(project.this_projects_shutdown_escalation().is_requested());
    let _ = project.stop();
}

/// The shutdown's reason names the lost GPU with a step open behind the barrier too.
#[cfg(target_os = "linux")]
#[test]
fn a_gpu_lost_with_a_step_open_is_named_as_the_reason_of_the_shutdown() {
    let project_directory =
        crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode()
            .expect("a project directory");
    let runner = crate::core::runtime::Runner::new().expect("Runner::new");
    let (project, gpu) = a_started_project(&runner, project_directory.path());
    let clock = ProjectClock::starting_now(crate::core::context::ProjectClockSpec::Stepped {
        step_ns: 1_000_000,
        pace: None,
        stop_after_steps: None,
    });
    assert_eq!(clock.open_the_waiting_step(), Some(0));
    let ((), infos) =
        crate::core::test_support::CapturedTracingEvents::infos_captured_while(|| {
            run_its_step_barrier_with_the_gpu_lost(&project, &gpu, &clock);
        });
    let name = gpu.device().inner.name();
    assert!(
        infos.iter().any(|info| {
            info.contains(&format!("the GPU `{name}` is lost")) && info.contains("was requested")
        }),
        "{infos:?}"
    );
    let _ = project.stop();
}

/// A step due in two seconds is waited for in short waits, each looking for a
/// loss of the GPU.
///
/// Fail-without-fix: look for a loss only as a step opens or while one runs,
/// and a slowly paced project shows nothing of it until its next step is due.
#[cfg(target_os = "linux")]
#[test]
fn a_gpu_lost_while_a_paced_step_is_not_due_yet_ends_the_wait_for_it() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU — skipping");
        return;
    };
    let clock = ProjectClock::starting_now(crate::core::context::ProjectClockSpec::Stepped {
        step_ns: 2_000_000_000,
        pace: Some(1.0),
        stop_after_steps: None,
    });
    assert_eq!(clock.open_the_waiting_step(), Some(0));
    let (_stop_requested, stop_request_arrival) = crossbeam_channel::bounded(1);

    let waited = with_the_gpu_lost_on_this_thread(|| {
        wait_until_the_step_after_is_due(&clock, &gpu, 0, &stop_request_arrival)
    });

    waited.expect_err("the lost GPU ends the wait");
}
