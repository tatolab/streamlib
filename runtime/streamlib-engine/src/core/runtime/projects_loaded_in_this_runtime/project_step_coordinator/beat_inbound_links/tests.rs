// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, BTreeSet};

use super::*;

fn node_ids(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

/// Links named `"<source>-><destination>"`, each its own id.
fn links(pairs: &[(&str, &str)]) -> Vec<OneLinkOfTheGraph> {
    pairs
        .iter()
        .map(|(source, destination)| OneLinkOfTheGraph {
            link_id: format!("{source}->{destination}"),
            source_node_run_id: source.to_string(),
            destination_node_run_id: destination.to_string(),
        })
        .collect()
}

fn expected(entries: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
    entries
        .iter()
        .map(|(node, link_ids)| {
            (
                node.to_string(),
                link_ids.iter().map(|id| id.to_string()).collect(),
            )
        })
        .collect()
}

/// A reactive node fed by a node on the beat follows it, and so does one fed
/// by that reactive node, through any number of them.
#[test]
fn a_reactive_chain_below_a_node_on_the_beat_follows_it_link_by_link() {
    let followed = beat_inbound_links_of_each_reactive_node(
        &node_ids(&["scene_render"]),
        &node_ids(&["output_transform", "grade"]),
        &links(&[
            ("scene_render", "output_transform"),
            ("output_transform", "grade"),
        ]),
    );

    assert_eq!(
        followed,
        expected(&[
            ("grade", &["output_transform->grade"]),
            ("output_transform", &["scene_render->output_transform"]),
        ])
    );
}

/// A compositor fed by two nodes on the beat waits on both links; one of its
/// layers fed by something off the beat is no beat inbound link.
#[test]
fn a_node_fed_by_two_on_the_beat_waits_on_both_and_on_nothing_else() {
    let followed = beat_inbound_links_of_each_reactive_node(
        &node_ids(&["scene_a", "scene_b"]),
        &node_ids(&["compositor"]),
        &links(&[
            ("scene_a", "compositor"),
            ("scene_b", "compositor"),
            ("image_file", "compositor"),
        ]),
    );

    assert_eq!(
        followed,
        expected(&[(
            "compositor",
            &["scene_a->compositor", "scene_b->compositor"]
        )])
    );
}

/// On a real clock a continuous node on an interval of its own, such as a
/// poll or a test pattern, keeps its own timing and is not on the beat, so a
/// reactive node it feeds follows nothing, nor does one below that.
#[test]
fn a_continuous_node_on_its_own_interval_is_not_on_the_beat() {
    let followed = beat_inbound_links_of_each_reactive_node(
        &BTreeSet::new(),
        &node_ids(&["grade", "preview_scale"]),
        &links(&[("test_pattern", "grade"), ("grade", "preview_scale")]),
    );

    assert_eq!(
        followed,
        expected(&[("grade", &[]), ("preview_scale", &[])])
    );
}

/// A reactive node reached only through a continuous node off the beat, or
/// through a manual one, does not follow the beat through it.
#[test]
fn the_beat_is_followed_through_reactive_nodes_alone() {
    let followed = beat_inbound_links_of_each_reactive_node(
        &node_ids(&["scene_render"]),
        &node_ids(&["after_the_poll"]),
        &links(&[("scene_render", "a_poll"), ("a_poll", "after_the_poll")]),
    );

    assert_eq!(followed, expected(&[("after_the_poll", &[])]));
}

/// A cycle of reactive nodes below a node on the beat follows it through the
/// link into the cycle alone: a link within the cycle brings a tick only once
/// the node it feeds ran on it, so waiting on one would hold the cycle.
#[test]
fn a_cycle_of_reactive_nodes_below_the_beat_follows_it_through_the_link_into_it() {
    let followed = beat_inbound_links_of_each_reactive_node(
        &node_ids(&["source"]),
        &node_ids(&["first", "second", "after"]),
        &links(&[
            ("source", "first"),
            ("first", "second"),
            ("second", "first"),
            ("second", "after"),
        ]),
    );

    assert_eq!(
        followed,
        expected(&[
            ("after", &["second->after"]),
            ("first", &["source->first"]),
            ("second", &[]),
        ])
    );
}

/// A link taken away is no beat inbound link any more, and a reactive node
/// left fed by nothing on the beat follows nothing.
#[test]
fn a_rewiring_takes_a_link_off_the_beat_and_a_node_off_it() {
    let both_wired = links(&[("scene_a", "compositor"), ("scene_b", "compositor")]);
    let scene_b_unwired = links(&[("scene_a", "compositor")]);
    let nothing_wired = links(&[]);
    let on_the_beat = node_ids(&["scene_a", "scene_b"]);
    let reactive = node_ids(&["compositor"]);

    assert_eq!(
        beat_inbound_links_of_each_reactive_node(&on_the_beat, &reactive, &both_wired),
        expected(&[(
            "compositor",
            &["scene_a->compositor", "scene_b->compositor"]
        )])
    );
    assert_eq!(
        beat_inbound_links_of_each_reactive_node(&on_the_beat, &reactive, &scene_b_unwired),
        expected(&[("compositor", &["scene_a->compositor"])])
    );
    assert_eq!(
        beat_inbound_links_of_each_reactive_node(&on_the_beat, &reactive, &nothing_wired),
        expected(&[("compositor", &[])])
    );
}
