// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::graph::{
    HowItRunsOnTheBeat, StepProgressOfOneNode, StepProgressOfOneNodeComponent,
};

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
