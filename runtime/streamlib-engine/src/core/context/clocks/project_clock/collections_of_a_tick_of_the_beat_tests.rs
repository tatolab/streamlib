// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::collections_of_a_tick_of_the_beat::{
    CollectionsOfATickOfTheBeat, DepthsACollectionStartsAmong, NodesOnTheBeatAndTheirLinks,
};

/// The place among a tick's collections of the one each depth from 0 to
/// `deepest` is in, for a graph of `nodes`, each on the beat at a depth, and
/// `links`, whose nodes named `cpu…` hand no frame program's ticks in.
fn place_at_each_depth(
    nodes: &[(&str, u32)],
    links: &[(&str, &str)],
    besides: &[DepthsACollectionStartsAmong],
    deepest: u32,
) -> Vec<usize> {
    let nodes = NodesOnTheBeatAndTheirLinks {
        depth_of_each_node: nodes
            .iter()
            .map(|(node, depth)| ((*node).to_owned(), *depth))
            .collect(),
        links: links
            .iter()
            .map(|(source, destination)| ((*source).to_owned(), (*destination).to_owned()))
            .collect(),
    };
    let collections = CollectionsOfATickOfTheBeat::of_the_nodes(
        &nodes,
        |node| !node.starts_with("cpu"),
        besides.iter().copied(),
    );
    (0..=deepest)
        .map(|depth| collections.place_of_the_one_at(depth))
        .collect()
}

/// Red with a collection started at each depth: three, not one.
#[test]
fn members_with_only_members_between_them_share_one_collection() {
    let nodes = [("a", 0), ("b", 1), ("c", 2)];
    let links = [("a", "b"), ("b", "c"), ("a", "c")];
    assert_eq!(place_at_each_depth(&nodes, &links, &[], 2), [0, 0, 0]);
}

/// Red with a node off the GPU passed over: the member it feeds is awaited in
/// the collection whose submission it waits for.
#[test]
fn a_member_fed_by_a_node_off_the_gpu_that_a_member_feeds_is_in_the_next_collection() {
    let nodes = [("a", 0), ("cpu", 1), ("b", 2)];
    let links = [("a", "cpu"), ("cpu", "b")];
    assert_eq!(place_at_each_depth(&nodes, &links, &[], 2), [0, 1, 1]);
}

/// Red with a node off the beat's part of the path ending it: the member past
/// two such nodes shares the first collection.
#[test]
fn a_path_through_several_nodes_off_the_gpu_counts_whether_or_not_they_are_on_the_beat() {
    let nodes = [("a", 0), ("cpu_one", 1), ("b", 3)];
    let links = [
        ("a", "cpu_one"),
        ("cpu_one", "cpu_off_the_beat"),
        ("cpu_off_the_beat", "b"),
    ];
    assert_eq!(place_at_each_depth(&nodes, &links, &[], 3), [0, 1, 1, 1]);
}

/// A node off the GPU that feeds no member, or that no member feeds, is waited
/// for by none.
///
/// Red with each such node starting a collection: a camera, or a node that only
/// reads a picture, costs a submission on every tick.
#[test]
fn a_node_off_the_gpu_at_an_end_of_the_graph_starts_no_collection() {
    let nodes = [("cpu_camera", 0), ("a", 1), ("cpu_reader", 2), ("b", 2)];
    let links = [("cpu_camera", "a"), ("a", "cpu_reader"), ("a", "b")];
    assert_eq!(place_at_each_depth(&nodes, &links, &[], 2), [0, 0, 0]);
}

/// Red with one collection started for each such path: three, not two.
#[test]
fn paths_side_by_side_through_nodes_off_the_gpu_start_one_collection() {
    let nodes = [
        ("a", 0),
        ("cpu_one", 1),
        ("b", 2),
        ("c", 1),
        ("cpu_two", 2),
        ("d", 3),
    ];
    let links = [
        ("a", "cpu_one"),
        ("cpu_one", "b"),
        ("c", "cpu_two"),
        ("cpu_two", "d"),
    ];
    assert_eq!(place_at_each_depth(&nodes, &links, &[], 3), [0, 0, 1, 1]);
}

/// A member once waited for too long is given a collection of its own, unless
/// one starts between it and the depth before already.
#[test]
fn a_depth_given_a_collection_of_its_own_starts_one() {
    let nodes = [("a", 0), ("b", 1), ("c", 2)];
    let links = [("a", "b"), ("b", "c")];
    let at_c = DepthsACollectionStartsAmong { up_to: 2, past: 1 };
    assert_eq!(place_at_each_depth(&nodes, &links, &[at_c], 2), [0, 0, 1]);
    assert_eq!(
        place_at_each_depth(&nodes, &links, &[at_c, at_c], 2),
        [0, 0, 1]
    );
}
