// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use parking_lot::RwLock;

use super::carries_handed_to_the_running_pool::{
    hand_each_running_function_node_pool_its_carries, take_back_what_a_refused_commit_carried,
};
use super::tests::{
    a_graph_carrying_a_picture_and_a_number_through_a_pool_each,
    a_graph_carrying_an_lfo_into_its_reader_through_the_pool, a_reader_in_the_app_process,
};
use super::{
    FunctionNodePoolKind,
    carry_each_island_its_reader_cannot_evaluate_through_the_function_node_pool,
    the_function_node_pool_of,
};
use crate::core::compiler::compiler_ops::function_node_island::tests::link;
use crate::core::graph::Graph;

#[test]
fn a_running_pool_that_cannot_take_its_carries_is_put_back_as_it_was() {
    let (mut graph, lfo, _, _) = a_graph_carrying_an_lfo_into_its_reader_through_the_pool();
    let pool = the_function_node_pool_of(&graph, FunctionNodePoolKind::ValuesOnEachTick)
        .expect("the project has a pool");
    let (ports_before, input_values_before) = {
        let pool = graph.traversal().v(&pool).first().unwrap();
        (pool.ports.clone(), pool.input_values.clone())
    };
    let links_before = graph.traversal().e(()).iter().count();
    let late_reader = a_reader_in_the_app_process(&mut graph);
    let late = link(&mut graph, (&lfo, "result"), (&late_reader, "in1"));
    let handed_to_running_pools =
        carry_each_island_its_reader_cannot_evaluate_through_the_function_node_pool(
            &mut graph,
            &mut vec![late_reader],
            &mut vec![late],
        )
        .unwrap();
    let [carries] = handed_to_running_pools.as_slice() else {
        panic!("the pool runs, so its carries are handed to its helper");
    };
    let graph = RwLock::new(graph);

    let refusal =
        hand_each_running_function_node_pool_its_carries(&graph, std::slice::from_ref(carries))
            .expect_err("a pool with no instance cannot take its carries");

    assert!(refusal.to_string().contains("has no instance"), "{refusal}");
    let graph = graph.read();
    let pool_after = graph.traversal().v(&pool).first().unwrap();
    assert_eq!(
        pool_after.ports, ports_before,
        "the pool's ports are put back"
    );
    assert_eq!(
        pool_after.input_values, input_values_before,
        "and so are the carries it names"
    );
    assert_eq!(
        graph.traversal().e(()).iter().count(),
        links_before,
        "no link through the pool's new ports is left behind"
    );
}

/// One commit gives both running pools a new link, and a pool refuses: the other, not handed its
/// carries yet, is put back too. One whose helper took them keeps their ports, which the helper
/// holds, and no pool keeps a link through a new port.
///
/// Fail-without-fix: put back only the pool that refused, and the other keeps the ports and links
/// of carries its helper never took.
#[test]
fn a_refusal_of_one_running_pool_takes_back_what_the_commit_carried_through_the_other() {
    for pools_that_took_theirs in [0, 1] {
        let (mut graph, [gate, lfo], _) =
            a_graph_carrying_a_picture_and_a_number_through_a_pool_each();
        let pools = [
            FunctionNodePoolKind::ValuesOnEachTick,
            FunctionNodePoolKind::MessagesHandedOn,
        ]
        .map(|kind| the_function_node_pool_of(&graph, kind).expect("the project has both pools"));
        let ports_and_input_values_of = |graph: &Graph| {
            pools.clone().map(|pool| {
                let pool = graph.traversal().v(&pool).first().unwrap();
                (pool.ports.clone(), pool.input_values.clone())
            })
        };
        let before = ports_and_input_values_of(&graph);
        let links_before = graph.traversal().e(()).iter().count();
        let late_readers = [(); 2].map(|()| a_reader_in_the_app_process(&mut graph));
        let mut late_links = vec![
            link(&mut graph, (&gate, "result"), (&late_readers[0], "in1")),
            link(&mut graph, (&lfo, "result"), (&late_readers[1], "in1")),
        ];
        let carries_of_each_pool =
            carry_each_island_its_reader_cannot_evaluate_through_the_function_node_pool(
                &mut graph,
                &mut late_readers.to_vec(),
                &mut late_links,
            )
            .unwrap();
        assert_eq!(carries_of_each_pool.len(), 2, "both pools run");
        let with_the_carries = ports_and_input_values_of(&graph);
        let graph = RwLock::new(graph);

        if pools_that_took_theirs == 0 {
            hand_each_running_function_node_pool_its_carries(&graph, &carries_of_each_pool)
                .expect_err("a pool with no instance cannot take its carries");
        } else {
            take_back_what_a_refused_commit_carried(
                &mut graph.write(),
                &carries_of_each_pool,
                pools_that_took_theirs,
            );
        }

        let graph = graph.read();
        let after = ports_and_input_values_of(&graph);
        for (index, pool_after) in after.iter().enumerate() {
            let expected = if index < pools_that_took_theirs {
                &with_the_carries[index]
            } else {
                &before[index]
            };
            assert_eq!(pool_after, expected, "pool {index}");
        }
        assert_eq!(graph.traversal().e(()).iter().count(), links_before);
    }
}
