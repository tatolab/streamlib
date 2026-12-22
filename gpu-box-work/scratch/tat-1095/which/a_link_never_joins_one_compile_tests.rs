// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeSet;

use super::super::beat_inbound_links::beat_inbound_links_of_each_reactive_node;
use super::*;

const NODES: [&str; 4] = ["a", "b", "c", "d"];

fn depths_of(continuous: &[&str], links: &[(&str, &str)]) -> BTreeMap<String, u32> {
    let set =
        |nodes: Vec<&str>| -> BTreeSet<String> { nodes.into_iter().map(str::to_owned).collect() };
    let roots = set(continuous.to_vec());
    let reactive = set(NODES
        .into_iter()
        .filter(|node| !continuous.contains(node))
        .collect());
    let links: Vec<_> = links
        .iter()
        .map(|(source, destination)| OneLinkOfTheGraph {
            link_id: format!("{source}->{destination}"),
            source_node_run_id: (*source).to_owned(),
            destination_node_run_id: (*destination).to_owned(),
        })
        .collect();
    depths_of_the_continuous_nodes_and_their_followers(
        &roots,
        &beat_inbound_links_of_each_reactive_node(&roots, &reactive, &links),
        &links,
    )
}

/// Over every graph of four nodes without a loop, each node continuous or
/// reactive, a node on the beat is deeper than every node on the beat it is
/// linked from, and a collection holds the ticks of one depth alone.
#[test]
fn a_node_is_never_at_the_depth_of_a_node_it_reads_from_without_a_loop() {
    let forward: Vec<(&str, &str)> = (0..NODES.len())
        .flat_map(|from| (from + 1..NODES.len()).map(move |to| (NODES[from], NODES[to])))
        .collect();
    let mut links_looked_at = 0;
    for which_links in 0..1_u32 << forward.len() {
        let links: Vec<_> = (0..forward.len())
            .filter(|link| which_links >> link & 1 == 1)
            .map(|link| forward[link])
            .collect();
        for which_continuous in 0..1_u32 << NODES.len() {
            let continuous: Vec<_> = (0..NODES.len())
                .filter(|node| which_continuous >> node & 1 == 1)
                .map(|node| NODES[node])
                .collect();
            let depths = depths_of(&continuous, &links);
            for (source, destination) in &links {
                if let (Some(source_depth), Some(destination_depth)) =
                    (depths.get(*source), depths.get(*destination))
                {
                    links_looked_at += 1;
                    assert!(
                        source_depth < destination_depth,
                        "{source}->{destination} of {links:?}, continuous {continuous:?}: {depths:?}"
                    );
                }
            }
        }
    }
    println!("{links_looked_at} links between two nodes on the beat");
    assert!(links_looked_at > 1000);
}

/// The exception: two continuous nodes in a loop are at one depth.
#[test]
fn two_continuous_nodes_in_a_loop_are_at_one_depth() {
    let depths = depths_of(&["a", "b"], &[("a", "b"), ("b", "a")]);
    println!("{depths:?}");
    assert_eq!(depths["a"], depths["b"]);
}

/// What the graph gives a chain behind a loop: x and y in the loop, y feeding
/// a, and a feeding b.
#[test]
fn a_chain_behind_a_loop_is_told_its_depths() {
    let depths = depths_of(
        &["a", "b", "c", "d"],
        &[("a", "b"), ("b", "a"), ("b", "c"), ("c", "d")],
    );
    println!("LOOP a and b in a loop, c behind it, d behind c: {depths:?}");
}
