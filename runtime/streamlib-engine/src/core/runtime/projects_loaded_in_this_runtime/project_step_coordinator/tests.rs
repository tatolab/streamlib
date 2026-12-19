// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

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
        runs_on_the_projects_beat: false,
        runs_when_an_input_arrives: false,
    };

const A_REACTIVE_NODE_IN_A_CALLBACK: StepProgressReadingOfOneNode = StepProgressReadingOfOneNode {
    finishes_every_step: false,
    steps_finished: 0,
    callbacks_in_flight: 1,
    panicked_mid_callback: false,
    stands_outside_the_step_barrier: false,
    waits_at_depth: 0,
    runs_on_the_projects_beat: false,
    runs_when_an_input_arrives: false,
};

const AN_IDLE_REACTIVE_NODE: StepProgressReadingOfOneNode = StepProgressReadingOfOneNode {
    finishes_every_step: false,
    steps_finished: 0,
    callbacks_in_flight: 0,
    panicked_mid_callback: false,
    stands_outside_the_step_barrier: false,
    waits_at_depth: 0,
    runs_on_the_projects_beat: false,
    runs_when_an_input_arrives: false,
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
            runs_on_the_projects_beat: false,
            runs_when_an_input_arrives: false,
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
