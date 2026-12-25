// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, BTreeSet};

use super::super::beat_inbound_links::beat_inbound_links_of_each_reactive_node;
use super::super::{StepLedgerEntryOfOneLink, StepLedgerEntryOfOneNode};
use super::*;
use crate::core::graph::StepProgressReadingOfOneNode;

/// A continuous node at `depth` that has not finished step 0, idle.
fn a_continuous_node_waiting_at(depth: u32) -> StepProgressReadingOfOneNode {
    StepProgressReadingOfOneNode {
        finishes_every_step: true,
        waits_at_depth: depth,
        ..StepProgressReadingOfOneNode::default()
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
            .map(|(index, step_progress)| {
                (
                    format!("p{index}"),
                    StepLedgerEntryOfOneNode {
                        display_name: format!("p{index}"),
                        step_progress,
                        has_failed: false,
                        is_restarting_its_helper_inside_the_barrier: false,
                    },
                )
            })
            .collect(),
        links_by_link_id: links
            .into_iter()
            .enumerate()
            .map(|(index, link)| (format!("l{index}"), link))
            .collect(),
        link_ids_off_the_balance: BTreeSet::new(),
    }
}

fn a_link(written_bags: u64, taken_bags: u64) -> StepLedgerEntryOfOneLink {
    StepLedgerEntryOfOneLink {
        written_bags,
        taken_bags,
        is_wired: true,
        ..StepLedgerEntryOfOneLink::default()
    }
}

fn continuous(node_ids: &[&str]) -> BTreeSet<String> {
    node_ids.iter().map(|node_id| node_id.to_string()).collect()
}

fn links<'graph>(
    pairs: &'graph [(&'graph str, &'graph str)],
) -> impl Iterator<Item = (&'graph str, &'graph str)> + Clone {
    pairs.iter().copied()
}

fn depths(pairs: &[(&str, u32)]) -> BTreeMap<String, u32> {
    pairs
        .iter()
        .map(|(node_id, depth)| (node_id.to_string(), *depth))
        .collect()
}

#[test]
fn the_next_wave_opens_to_the_shallowest_continuous_node_still_waiting() {
    let finished = StepProgressReadingOfOneNode {
        steps_finished: 1,
        ..a_continuous_node_waiting_at(0)
    };
    let reading = a_reading(
        [
            finished,
            a_continuous_node_waiting_at(2),
            a_continuous_node_waiting_at(1),
        ],
        [a_link(3, 3)],
    );
    assert_eq!(
        reading.wave_that_may_open(0, &StepLedgerLinkBaselines::default()),
        Some(1)
    );
}

#[test]
fn a_reactive_node_mid_callback_holds_the_next_wave_shut() {
    let reactive_in_a_callback = StepProgressReadingOfOneNode {
        callbacks_in_flight: 1,
        ..StepProgressReadingOfOneNode::default()
    };
    let reading = a_reading(
        [reactive_in_a_callback, a_continuous_node_waiting_at(1)],
        [],
    );
    assert_eq!(
        reading.wave_that_may_open(0, &StepLedgerLinkBaselines::default()),
        None
    );
}

#[test]
fn a_continuous_node_mid_callback_holds_the_next_wave_shut() {
    let running = StepProgressReadingOfOneNode {
        callbacks_in_flight: 1,
        ..a_continuous_node_waiting_at(0)
    };
    let reading = a_reading([running, a_continuous_node_waiting_at(1)], []);
    assert_eq!(
        reading.wave_that_may_open(0, &StepLedgerLinkBaselines::default()),
        None
    );
}

#[test]
fn a_bag_still_in_flight_holds_the_next_wave_shut() {
    let reading = a_reading([a_continuous_node_waiting_at(1)], [a_link(2, 1)]);
    assert_eq!(
        reading.wave_that_may_open(0, &StepLedgerLinkBaselines::default()),
        None
    );
}

#[test]
fn no_wave_opens_once_no_continuous_node_waits_on_one() {
    let reading = a_reading([StepProgressReadingOfOneNode::default()], []);
    assert_eq!(
        reading.wave_that_may_open(0, &StepLedgerLinkBaselines::default()),
        None
    );
}

#[test]
fn a_chain_of_continuous_nodes_counts_through_the_reactive_nodes_between_them() {
    assert_eq!(
        depths_of_the_nodes_in_each_step(
            &continuous(&["camera", "blur", "display"]),
            links(&[
                ("camera", "resize"),
                ("resize", "blur"),
                ("blur", "display"),
            ]),
        ),
        depths(&[("camera", 0), ("blur", 1), ("display", 2)])
    );
}

#[test]
fn a_node_fed_by_two_branches_takes_the_longer_one() {
    assert_eq!(
        depths_of_the_nodes_in_each_step(
            &continuous(&["a", "b", "c", "mix"]),
            links(&[("a", "b"), ("b", "c"), ("c", "mix"), ("a", "mix")]),
        ),
        depths(&[("a", 0), ("b", 1), ("c", 2), ("mix", 3)])
    );
}

#[test]
fn a_cycle_stops_growing_at_the_graphs_node_count() {
    let found = depths_of_the_nodes_in_each_step(
        &continuous(&["a", "b"]),
        links(&[("a", "b"), ("b", "a")]),
    );
    assert!(found.values().all(|depth| *depth <= 2), "{found:?}");
}

#[test]
fn a_continuous_node_nothing_feeds_runs_in_the_first_wave() {
    assert_eq!(
        depths_of_the_nodes_in_each_step(&continuous(&["alone"]), links(&[])),
        depths(&[("alone", 0)])
    );
}

fn reactive(node_ids: &[&str]) -> BTreeSet<String> {
    node_ids.iter().map(|node_id| node_id.to_string()).collect()
}

/// The depths of `continuous_node_ids` and the nodes of `reactive_node_ids`
/// that follow them, joined by `links`.
fn depths_of_the_continuous_nodes_and_the_reactive_nodes_following_them(
    continuous_node_ids: &BTreeSet<String>,
    reactive_node_ids: &BTreeSet<String>,
    links: &[OneLinkOfTheGraph],
) -> BTreeMap<String, u32> {
    depths_of_the_continuous_nodes_and_their_followers(
        continuous_node_ids,
        &beat_inbound_links_of_each_reactive_node(continuous_node_ids, reactive_node_ids, links),
        links,
    )
}

fn links_with_their_ids(pairs: &[(&str, &str)]) -> Vec<OneLinkOfTheGraph> {
    pairs
        .iter()
        .map(|(source, destination)| OneLinkOfTheGraph {
            link_id: format!("{source}->{destination}"),
            source_node_run_id: source.to_string(),
            destination_node_run_id: destination.to_string(),
            carries_what_a_function_node_answers: false,
        })
        .collect()
}

/// A reactive node between two continuous nodes follows the step in a wave of
/// its own, after the one feeding it and before the one it feeds.
#[test]
fn a_reactive_node_fed_by_a_continuous_node_runs_in_a_wave_of_its_own() {
    assert_eq!(
        depths_of_the_continuous_nodes_and_the_reactive_nodes_following_them(
            &continuous(&["camera", "blur", "display"]),
            &reactive(&["resize", "grade"]),
            &links_with_their_ids(&[
                ("camera", "resize"),
                ("resize", "blur"),
                ("blur", "grade"),
                ("grade", "display"),
            ]),
        ),
        depths(&[
            ("camera", 0),
            ("resize", 1),
            ("blur", 2),
            ("grade", 3),
            ("display", 4)
        ])
    );
}

/// A reactive node no continuous node feeds, such as one fed only by a node
/// paced by real time, waits on no wave and runs on what arrives.
#[test]
fn a_reactive_node_no_continuous_node_feeds_waits_on_no_wave() {
    assert_eq!(
        depths_of_the_continuous_nodes_and_the_reactive_nodes_following_them(
            &continuous(&["scene_render"]),
            &reactive(&["after_the_camera", "after_that"]),
            &links_with_their_ids(&[("after_the_camera", "after_that")]),
        ),
        depths(&[("scene_render", 0)])
    );
}
