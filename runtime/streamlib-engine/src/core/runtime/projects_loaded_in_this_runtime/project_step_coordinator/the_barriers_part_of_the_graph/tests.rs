// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::compiler::compiler_ops::function_node_island::tests::{
    a_class_node_feeding_remap_into_a_helper_reader, a_graph_resolving_three_function_node_types,
};
use crate::core::compiler::compiler_ops::function_node_island::wire_a_link_from_a_function_node_island_into_its_reader;
use crate::core::graph::LinkUniqueId;

fn where_the_link_is_read(graph: &Graph, link_id: &LinkUniqueId) -> Vec<OneLinkOfTheGraph> {
    a_link_where_it_is_read(graph, graph.traversal().e(link_id).first().unwrap())
}

/// A class node feeding `remap`, whose value a helper's node reads, is a source of that node: the
/// island is evaluated at its read.
///
/// Fail-without-fix: the link ends at `remap`, which runs nowhere, so its reader is no follower
/// of the class node and runs on a tick before the class node's value of it came.
#[test]
fn a_link_into_an_island_is_a_link_to_the_node_that_reads_the_island() {
    let mut graph = a_graph_resolving_three_function_node_types();
    let (_, reader, into_the_island, into_the_reader) =
        a_class_node_feeding_remap_into_a_helper_reader(&mut graph);
    wire_a_link_from_a_function_node_island_into_its_reader(
        &mut graph,
        &into_the_reader,
        &crate::iceoryx2::Iceoryx2Node::for_this_test_process(),
    )
    .unwrap();
    let source = graph
        .traversal()
        .e(&into_the_island)
        .first()
        .unwrap()
        .source()
        .node_run_id()
        .to_string();

    let read_at = where_the_link_is_read(&graph, &into_the_island);

    assert_eq!(read_at.len(), 1);
    assert_eq!(read_at[0].source_node_run_id, source);
    assert_eq!(read_at[0].destination_node_run_id, reader.to_string());
    assert!(!read_at[0].carries_what_a_function_node_answers);
    assert_ne!(
        read_at[0].link_id,
        into_the_island.to_string(),
        "the reader reads the channel under the identity of its own read"
    );
}
