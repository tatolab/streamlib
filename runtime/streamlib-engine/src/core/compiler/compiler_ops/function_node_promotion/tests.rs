// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::Value as JsonValue;

use super::*;
use crate::core::compiler::compiler_ops::function_node_island::tests::{
    a_class_node_feeding_remap_into_a_helper_reader, a_function_node_type,
    a_graph_resolving_these_function_node_types, a_graph_resolving_three_function_node_types,
    a_helper_reader_before_its_setup, a_helper_reader_before_its_setup_driven_in,
    a_python_node_with_a_value_input_in1, add_a_node, link, reader_setup_command_ports,
    the_refusal_of_a_commit,
};
use crate::core::compiler::compiler_ops::function_node_island::{
    HowALinkIsWired, how_a_link_is_wired, the_island_feeding_a_link,
    wire_a_link_from_a_function_node_island_into_its_reader,
};
use crate::core::graph::{FunctionNodeRanCompiledComponent, HowItsHelpersRanAFunctionNode};
use crate::core::test_support::make_in1_an_input_handed_to_its_node;

const NOTHING_REMOVED: WhatTheCompileCarryingAPromotionRemoves<'static> =
    WhatTheCompileCarryingAPromotionRemoves {
        nodes: &[],
        links: &[],
    };

fn the_link_state_of(graph: &Graph, link_id: &LinkUniqueId) -> Option<LinkState> {
    graph
        .traversal()
        .e(link_id)
        .first()
        .and_then(|link| link.get::<LinkStateComponent>())
        .map(|state| state.0)
}

fn the_process_execution_promoted_to(
    graph: &Graph,
    node_id: &NodeRunId,
) -> Option<ProcessExecution> {
    graph
        .traversal()
        .v(node_id)
        .first()
        .and_then(|node| node.get::<FunctionNodePromotedToItsOwnProcessComponent>())
        .map(|promotion| promotion.process_execution)
}

/// `lfo` feeds `remap`, which feeds a reader's helper as one island.
struct OneIslandIntoOneReader {
    graph: Graph,
    lfo: NodeRunId,
    remap: NodeRunId,
    reader: NodeRunId,
    lfo_into_remap: LinkUniqueId,
    remap_into_the_reader: LinkUniqueId,
}

fn one_island_into_one_reader_driven_in(
    reader_process_execution: ProcessExecution,
) -> OneIslandIntoOneReader {
    let mut graph = a_graph_resolving_three_function_node_types();
    let lfo = add_a_node(&mut graph, "test_ops:lfo", JsonValue::Null);
    let remap = add_a_node(&mut graph, "test_ops:remap", JsonValue::Null);
    let reader = a_helper_reader_before_its_setup_driven_in(&mut graph, reader_process_execution);
    let lfo_into_remap = link(&mut graph, (&lfo, "result"), (&remap, "x"));
    let remap_into_the_reader = link(&mut graph, (&remap, "result"), (&reader, "in1"));
    if reader_process_execution == ProcessExecution::Reactive {
        let source_that_wakes_the_reader = add_a_node(
            &mut graph,
            crate::core::test_support::MockOutputOnlyNode::node_class_import_path().as_str(),
            JsonValue::Null,
        );
        link(
            &mut graph,
            (&source_that_wakes_the_reader, "out1"),
            (&reader, "in1"),
        );
    }
    wire_a_link_from_a_function_node_island_into_its_reader(
        &mut graph,
        &remap_into_the_reader,
        &crate::iceoryx2::Iceoryx2Node::for_this_test_process(),
    )
    .unwrap();
    OneIslandIntoOneReader {
        graph,
        lfo,
        remap,
        reader,
        lfo_into_remap,
        remap_into_the_reader,
    }
}

#[test]
fn a_crashed_function_node_leaves_its_readers_island_and_what_it_reads_becomes_its_own_island() {
    let OneIslandIntoOneReader {
        mut graph,
        lfo,
        remap,
        reader,
        lfo_into_remap,
        remap_into_the_reader,
    } = one_island_into_one_reader_driven_in(ProcessExecution::Continuous { interval_ms: 25 });
    assert_eq!(
        reader_setup_command_ports(&graph, &reader)["islands"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );

    let planned = plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &remap,
        &reader,
        "function node `remap` crashed its helper process during its call.",
        &NOTHING_REMOVED,
    )
    .unwrap();

    assert_eq!(planned.nodes_to_add, vec![remap.clone()]);
    assert_eq!(
        planned.links_to_add.iter().collect::<HashSet<_>>(),
        HashSet::from([&lfo_into_remap, &remap_into_the_reader])
    );
    assert_eq!(
        reader_setup_command_ports(&graph, &reader)["islands"],
        serde_json::json!([]),
        "the reader's next helper evaluates no island"
    );
    assert_eq!(
        the_process_execution_promoted_to(&graph, &remap),
        Some(ProcessExecution::Continuous { interval_ms: 25 }),
        "the promoted node runs at its reader's frame interval"
    );
    assert!(!runs_inside_the_read_of_each_node_it_feeds(&graph, &remap));
    assert!(runs_inside_the_read_of_each_node_it_feeds(&graph, &lfo));
    assert_eq!(
        how_a_link_is_wired(&graph, &lfo_into_remap).unwrap(),
        HowALinkIsWired::AsTheIslandItsReaderEvaluatesAtEachRead
    );
    assert_eq!(
        how_a_link_is_wired(&graph, &remap_into_the_reader).unwrap(),
        HowALinkIsWired::ThroughAChannel
    );
    for link_id in [&lfo_into_remap, &remap_into_the_reader] {
        assert_eq!(the_link_state_of(&graph, link_id), Some(LinkState::Pending));
    }
}

#[test]
fn a_promoted_function_node_reading_a_class_node_reads_its_channel_in_its_own_helper() {
    let mut graph = a_graph_resolving_three_function_node_types();
    let (remap, reader, into_the_island, into_the_reader) =
        a_class_node_feeding_remap_into_a_helper_reader(&mut graph);
    wire_a_link_from_a_function_node_island_into_its_reader(
        &mut graph,
        &into_the_reader,
        &crate::iceoryx2::Iceoryx2Node::for_this_test_process(),
    )
    .unwrap();
    assert!(
        graph
            .traversal()
            .e(&into_the_island)
            .first()
            .unwrap()
            .has::<LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent>()
    );

    let planned = plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &remap,
        &reader,
        "function node `remap` crashed its helper process during its call.",
        &NOTHING_REMOVED,
    )
    .expect("a function node reading a class node is promoted");

    assert!(!runs_inside_the_read_of_each_node_it_feeds(&graph, &remap));
    assert!(planned.links_to_add.contains(&into_the_island));
    assert!(
        !graph
            .traversal()
            .e(&into_the_island)
            .first()
            .unwrap()
            .has::<LinkReadThroughTheReaderOfItsFunctionNodeIslandComponent>(),
        "the read its old reader held is closed"
    );
    assert_eq!(
        the_link_state_of(&graph, &into_the_island),
        Some(LinkState::Pending)
    );
    assert_eq!(
        how_a_link_is_wired(&graph, &into_the_island).unwrap(),
        HowALinkIsWired::ThroughAChannel,
        "the class node's channel reaches the promoted node's own helper"
    );
}

#[test]
fn every_function_node_downstream_of_the_crashed_one_moves_with_it() {
    let OneIslandIntoOneReader {
        mut graph,
        lfo,
        remap,
        reader,
        ..
    } = one_island_into_one_reader_driven_in(ProcessExecution::Continuous { interval_ms: 10 });

    let planned = plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &lfo,
        &reader,
        "function node `lfo` stalled.",
        &NOTHING_REMOVED,
    )
    .unwrap();

    assert_eq!(
        planned.nodes_to_add.iter().collect::<HashSet<_>>(),
        HashSet::from([&lfo, &remap])
    );
    assert!(!runs_inside_the_read_of_each_node_it_feeds(&graph, &lfo));
    assert!(!runs_inside_the_read_of_each_node_it_feeds(&graph, &remap));
}

#[test]
fn a_promotion_out_of_a_reader_with_no_frame_interval_runs_at_the_default_interval() {
    let OneIslandIntoOneReader {
        mut graph,
        remap,
        reader,
        ..
    } = one_island_into_one_reader_driven_in(ProcessExecution::Reactive);

    plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &remap,
        &reader,
        "function node `remap` stalled.",
        &NOTHING_REMOVED,
    )
    .unwrap();

    assert_eq!(
        the_process_execution_promoted_to(&graph, &remap),
        Some(ProcessExecution::Continuous {
            interval_ms: PROMOTED_FUNCTION_NODE_INTERVAL_MS_FOR_A_READER_WITH_NONE
        })
    );
}

#[test]
fn a_promotion_that_would_re_island_a_second_running_reader_is_refused_changing_nothing() {
    let OneIslandIntoOneReader {
        mut graph,
        remap,
        reader,
        remap_into_the_reader,
        ..
    } = one_island_into_one_reader_driven_in(ProcessExecution::Continuous { interval_ms: 10 });
    let second_reader = a_helper_reader_before_its_setup_driven_in(
        &mut graph,
        ProcessExecution::Continuous { interval_ms: 10 },
    );
    link(&mut graph, (&remap, "result"), (&second_reader, "in1"));

    let refusal = plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &remap,
        &reader,
        "function node `remap` stalled.",
        &NOTHING_REMOVED,
    )
    .unwrap_err()
    .to_string();

    let second_reader_name = the_name_in_the_graph_of(&graph, &second_reader);
    assert!(
        refusal.contains(&format!("`{second_reader_name}`")),
        "{refusal}"
    );
    assert!(runs_inside_the_read_of_each_node_it_feeds(&graph, &remap));
    assert_eq!(
        reader_setup_command_ports(&graph, &reader)["islands"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(
        the_link_state_of(&graph, &remap_into_the_reader),
        Some(LinkState::Wired)
    );
}

#[test]
fn a_promotion_whose_link_the_same_compile_removes_is_refused_changing_nothing() {
    let OneIslandIntoOneReader {
        mut graph,
        lfo,
        reader,
        lfo_into_remap,
        remap_into_the_reader,
        ..
    } = one_island_into_one_reader_driven_in(ProcessExecution::Continuous { interval_ms: 10 });

    let refusal = plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &lfo,
        &reader,
        "function node `lfo` stalled.",
        &WhatTheCompileCarryingAPromotionRemoves {
            nodes: &[],
            links: std::slice::from_ref(&lfo_into_remap),
        },
    )
    .unwrap_err()
    .to_string();

    assert!(refusal.contains("the same change removes"), "{refusal}");
    assert!(runs_inside_the_read_of_each_node_it_feeds(&graph, &lfo));
    assert_eq!(
        the_link_state_of(&graph, &remap_into_the_reader),
        Some(LinkState::Wired)
    );
}

#[test]
fn a_link_into_a_promoted_function_node_from_a_node_that_is_not_one_is_a_channel() {
    let OneIslandIntoOneReader {
        mut graph,
        remap,
        reader,
        ..
    } = one_island_into_one_reader_driven_in(ProcessExecution::Continuous { interval_ms: 10 });
    plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &remap,
        &reader,
        "function node `remap` stalled.",
        &NOTHING_REMOVED,
    )
    .unwrap();
    let process_node = add_a_node(
        &mut graph,
        crate::core::test_support::MockOutputOnlyNode::node_class_import_path().as_str(),
        JsonValue::Null,
    );

    let into_the_promoted_node = link(&mut graph, (&process_node, "out1"), (&remap, "x"));

    assert_eq!(
        how_a_link_is_wired(&graph, &into_the_promoted_node).unwrap(),
        HowALinkIsWired::ThroughAChannel
    );
}

#[test]
fn a_function_node_already_out_of_its_readers_islands_is_not_promoted_again() {
    let OneIslandIntoOneReader {
        mut graph,
        remap,
        reader,
        ..
    } = one_island_into_one_reader_driven_in(ProcessExecution::Continuous { interval_ms: 10 });
    plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &remap,
        &reader,
        "first",
        &NOTHING_REMOVED,
    )
    .unwrap();

    let refusal = plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &remap,
        &reader,
        "second",
        &NOTHING_REMOVED,
    )
    .unwrap_err()
    .to_string();

    assert!(
        refusal.contains("is not a function node inside"),
        "{refusal}"
    );
}

#[test]
fn graph_shows_each_promotion_under_the_promoted_nodes_metrics() {
    let OneIslandIntoOneReader {
        mut graph,
        lfo,
        remap,
        reader,
        ..
    } = one_island_into_one_reader_driven_in(ProcessExecution::Continuous { interval_ms: 10 });
    let planned = plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &lfo,
        &reader,
        "function node `lfo` stalled.",
        &NOTHING_REMOVED,
    )
    .unwrap();

    record_each_promotion_on_its_nodes_metrics(&mut graph, &planned);

    for promoted_id in [&lfo, &remap] {
        let metrics = graph
            .traversal()
            .v(promoted_id)
            .first()
            .filter(|node| node.has::<NodeMetrics>())
            .and_then(|node| node.render_components().metrics)
            .map(|metrics| serde_json::to_value(metrics).unwrap())
            .unwrap();
        assert_eq!(
            metrics["promoted_out_of_its_readers_islands"],
            serde_json::json!({
                "promotions": 1,
                "after_crashing_the_helper_of": the_name_in_the_graph_of(&graph, &reader),
                "reason": "function node `lfo` stalled.",
            }),
            "{metrics}"
        );
    }
}

/// A graph resolving `lfo`, `remap` and `mix` with no state, and `counter`
/// and `second_counter`, which carry one.
fn a_graph_resolving_two_stateful_function_node_types() -> Graph {
    let stateful = |import_path| {
        let mut descriptor = a_function_node_type(import_path, &[], &["result"]);
        descriptor.function_node_state_fields = vec!["calls".to_string()];
        descriptor
    };
    a_graph_resolving_these_function_node_types([
        a_function_node_type("test_ops:lfo", &[], &["result"]),
        a_function_node_type("test_ops:remap", &["x"], &["result"]),
        a_function_node_type("test_ops:mix", &["a", "b"], &["result"]),
        stateful("test_ops:counter"),
        stateful("test_ops:second_counter"),
    ])
}

fn every_node_of(graph: &Graph) -> Vec<NodeRunId> {
    graph.traversal().v(()).ids()
}

fn is_promoted_with_the_stateful_interval(graph: &Graph, node_id: &NodeRunId) -> bool {
    the_process_execution_promoted_to(graph, node_id)
        == Some(ProcessExecution::Continuous {
            interval_ms: STATEFUL_FUNCTION_NODE_INTERVAL_MS,
        })
}

/// A stateful node moves out of the islands by itself; the stateless node it
/// feeds stays in its reader's island and reads it at a port of that reader.
///
/// Mental-revert: moving every function node downstream with it promotes
/// `remap` too.
#[test]
fn a_stateful_node_moves_out_of_the_islands_alone_and_what_it_feeds_stays_inline() {
    let mut graph = a_graph_resolving_two_stateful_function_node_types();
    let counter = add_a_node(&mut graph, "test_ops:counter", JsonValue::Null);
    let remap = add_a_node(&mut graph, "test_ops:remap", JsonValue::Null);
    let first_reader = a_helper_reader_before_its_setup(&mut graph);
    let second_reader = a_helper_reader_before_its_setup(&mut graph);
    let counter_into_the_first_reader =
        link(&mut graph, (&counter, "result"), (&first_reader, "in1"));
    let counter_into_remap = link(&mut graph, (&counter, "result"), (&remap, "x"));
    link(&mut graph, (&remap, "result"), (&second_reader, "in1"));
    let added = every_node_of(&graph);

    place_each_stateful_function_node_in_a_process_of_its_own(&mut graph, &added);

    assert!(is_promoted_with_the_stateful_interval(&graph, &counter));
    assert!(runs_inside_the_read_of_each_node_it_feeds(&graph, &remap));
    assert_eq!(
        how_a_link_is_wired(&graph, &counter_into_the_first_reader).unwrap(),
        HowALinkIsWired::ThroughAChannel
    );
    assert_eq!(
        how_a_link_is_wired(&graph, &counter_into_remap).unwrap(),
        HowALinkIsWired::ThroughAChannelReadByTheReaderOfItsFunctionNodeIsland
    );
}

/// A stateful node one reader reads, or none yet, moves out as it is added,
/// so a reader wired to it later is one more link out of its helper; a
/// stateless node stays inline however many read it.
///
/// Mental-revert: moving only a stateful node several readers read leaves
/// both counters in their readers' islands.
#[test]
fn a_stateful_node_moves_out_with_one_reader_or_none_and_a_stateless_one_stays_inline() {
    let mut graph = a_graph_resolving_two_stateful_function_node_types();
    let counter = add_a_node(&mut graph, "test_ops:counter", JsonValue::Null);
    let unread_counter = add_a_node(&mut graph, "test_ops:second_counter", JsonValue::Null);
    let lfo = add_a_node(&mut graph, "test_ops:lfo", JsonValue::Null);
    let counters_reader = a_helper_reader_before_its_setup(&mut graph);
    let first_lfo_reader = a_helper_reader_before_its_setup(&mut graph);
    let second_lfo_reader = a_helper_reader_before_its_setup(&mut graph);
    link(&mut graph, (&counter, "result"), (&counters_reader, "in1"));
    link(&mut graph, (&lfo, "result"), (&first_lfo_reader, "in1"));
    link(&mut graph, (&lfo, "result"), (&second_lfo_reader, "in1"));
    let added = every_node_of(&graph);

    place_each_stateful_function_node_in_a_process_of_its_own(&mut graph, &added);

    assert!(is_promoted_with_the_stateful_interval(&graph, &counter));
    assert!(is_promoted_with_the_stateful_interval(
        &graph,
        &unread_counter
    ));
    assert!(runs_inside_the_read_of_each_node_it_feeds(&graph, &lfo));
}

/// A second reader added while the counter's first reader runs takes one more
/// link out of the counter's helper: nothing is refused, and the counter
/// keeps the helper, and the report, it was placed with.
///
/// Mental-revert: refusing a second reader of a running stateful node names
/// the running reader and leaves the new one unwired.
#[test]
fn a_second_reader_added_while_playing_reads_the_stateful_node_through_a_channel() {
    let mut graph = a_graph_resolving_two_stateful_function_node_types();
    let counter = add_a_node(&mut graph, "test_ops:counter", JsonValue::Null);
    let running_reader = a_helper_reader_before_its_setup(&mut graph);
    link(&mut graph, (&counter, "result"), (&running_reader, "in1"));
    let added_at_the_start = every_node_of(&graph);
    place_each_stateful_function_node_in_a_process_of_its_own(&mut graph, &added_at_the_start);
    let report_placed_with = the_report_its_own_helper_notes_on(&graph, &counter);

    let new_reader = a_helper_reader_before_its_setup(&mut graph);
    let counter_into_the_new_reader = link(&mut graph, (&counter, "result"), (&new_reader, "in1"));
    place_each_stateful_function_node_in_a_process_of_its_own(
        &mut graph,
        std::slice::from_ref(&new_reader),
    );

    assert!(is_promoted_with_the_stateful_interval(&graph, &counter));
    assert!(std::sync::Arc::ptr_eq(
        &report_placed_with,
        &the_report_its_own_helper_notes_on(&graph, &counter)
    ));
    assert_eq!(
        how_a_link_is_wired(&graph, &counter_into_the_new_reader).unwrap(),
        HowALinkIsWired::ThroughAChannel
    );
}

/// Each stateful node moves out by itself, one reading another included; the
/// stateless `mix` both feed stays in its reader's island.
#[test]
fn each_stateful_node_moves_out_and_the_stateless_node_both_feed_stays_inline() {
    let mut graph = a_graph_resolving_two_stateful_function_node_types();
    let counter = add_a_node(&mut graph, "test_ops:counter", JsonValue::Null);
    let second_counter = add_a_node(&mut graph, "test_ops:second_counter", JsonValue::Null);
    let mix = add_a_node(&mut graph, "test_ops:mix", JsonValue::Null);
    let mix_reader = a_helper_reader_before_its_setup(&mut graph);
    link(&mut graph, (&counter, "result"), (&mix, "a"));
    link(&mut graph, (&second_counter, "result"), (&mix, "b"));
    link(&mut graph, (&mix, "result"), (&mix_reader, "in1"));
    let added = every_node_of(&graph);

    place_each_stateful_function_node_in_a_process_of_its_own(&mut graph, &added);

    for stateful in [&counter, &second_counter] {
        assert!(is_promoted_with_the_stateful_interval(&graph, stateful));
    }
    assert!(runs_inside_the_read_of_each_node_it_feeds(&graph, &mix));
}

fn is_evaluated_at_setup(graph: &Graph, node_id: &NodeRunId) -> Option<bool> {
    graph
        .traversal()
        .v(node_id)
        .first()
        .and_then(|node| node.get::<FunctionNodePromotedToItsOwnProcessComponent>())
        .map(|promotion| promotion.evaluated_at_setup)
}

/// A stateful node is promoted evaluated at its setup when a reader reads it
/// through a setting read at setup, so that reader is built with its value,
/// and not otherwise.
///
/// Mental-revert: promoting every node unevaluated at setup builds the setting's node with the
/// setting's own value.
#[test]
fn a_stateful_node_is_evaluated_at_setup_only_when_it_feeds_a_setting() {
    for feeds_a_setting in [true, false] {
        let mut graph = a_graph_resolving_two_stateful_function_node_types();
        let counter = add_a_node(&mut graph, "test_ops:counter", JsonValue::Null);
        let reader = a_helper_reader_before_its_setup(&mut graph);
        if feeds_a_setting {
            make_in1_an_input_handed_to_its_node(&mut graph, reader.as_str());
        }
        link(&mut graph, (&counter, "result"), (&reader, "in1"));
        let added = every_node_of(&graph);

        place_each_stateful_function_node_in_a_process_of_its_own(&mut graph, &added);

        assert_eq!(
            is_evaluated_at_setup(&graph, &counter),
            Some(feeds_a_setting),
            "feeds a setting: {feeds_a_setting}"
        );
    }
}

/// A stateful node is promoted evaluated at its setup when it feeds a value input of a node
/// written as one function in Python, whose computed values are first built with what that
/// input holds as the node sets up, so they are built with the stateful node's value.
///
/// Mental-revert: promoting it evaluated at setup only when it feeds a setting leaves the
/// Python node's computed values built with the input's own value first.
#[test]
fn a_stateful_node_feeding_a_python_value_input_is_evaluated_at_setup() {
    let mut graph = a_graph_resolving_two_stateful_function_node_types();
    let counter = add_a_node(&mut graph, "test_ops:counter", JsonValue::Null);
    let reader = a_python_node_with_a_value_input_in1(
        &mut graph,
        ProcessExecution::Continuous { interval_ms: 10 },
    );
    link(&mut graph, (&counter, "result"), (&reader, "in1"));
    let added = every_node_of(&graph);

    place_each_stateful_function_node_in_a_process_of_its_own(&mut graph, &added);

    assert_eq!(is_evaluated_at_setup(&graph, &counter), Some(true));
    assert!(graph.is_an_input_its_node_is_first_built_with(&reader, "in1"));
    assert!(!graph.is_a_setting_whose_wire_the_engine_reads(&reader, "in1"));
}

/// A function node that crashed the helper of a Python node whose value input it feeds moves
/// out unevaluated at its setup: evaluating it there is the call that crashed, which no
/// watchdog guards in a setup, so its own helper's crash or stall is never told apart.
///
/// Mental-revert: evaluating every promoted node at setup when it feeds such an input makes the
/// promoted node's helper crash or stall in its setup, past what the engine names as a crash.
#[test]
fn a_function_node_that_crashed_a_python_nodes_helper_is_not_evaluated_at_setup() {
    let mut graph = a_graph_resolving_three_function_node_types();
    let remap = add_a_node(&mut graph, "test_ops:remap", JsonValue::Null);
    let reader = a_python_node_with_a_value_input_in1(
        &mut graph,
        ProcessExecution::Continuous { interval_ms: 25 },
    );
    let remap_into_the_reader = link(&mut graph, (&remap, "result"), (&reader, "in1"));
    wire_a_link_from_a_function_node_island_into_its_reader(
        &mut graph,
        &remap_into_the_reader,
        &crate::iceoryx2::Iceoryx2Node::for_this_test_process(),
    )
    .unwrap();

    plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &remap,
        &reader,
        "function node `remap` crashed its helper process during its call.",
        &NOTHING_REMOVED,
    )
    .unwrap();

    assert_eq!(is_evaluated_at_setup(&graph, &remap), Some(false));
    assert!(graph.is_an_input_its_node_is_first_built_with(&reader, "in1"));
}

fn the_ran_compiled_graph_renders_on(graph: &Graph, node_id: &NodeRunId) -> Option<bool> {
    let node = graph
        .traversal()
        .v(node_id)
        .first()
        .expect("the promoted function node is in the graph");
    assert!(
        node.has::<FunctionNodeRanCompiledComponent>(),
        "a promoted function node carries the report `graph` renders"
    );
    node.render_components().ran_compiled
}

fn the_report_its_own_helper_notes_on(
    graph: &Graph,
    node_id: &NodeRunId,
) -> std::sync::Arc<HowItsHelpersRanAFunctionNode> {
    graph
        .traversal()
        .v(node_id)
        .first()
        .and_then(|node| node.get::<FunctionNodePromotedToItsOwnProcessComponent>())
        .map(|promotion| std::sync::Arc::clone(&promotion.how_its_own_helper_ran_it))
        .expect("the node was promoted")
}

/// A stateful node is evaluated by no reader, so the helper of its own is
/// what reports how it ran it.
///
/// Fail-without-fix: the node carries no report its own helper notes on,
/// and `graph` shows `ran_compiled: null` for as long as it runs.
#[test]
fn a_stateful_node_shows_how_its_own_helper_ran_it() {
    let mut graph = a_graph_resolving_two_stateful_function_node_types();
    let counter = add_a_node(&mut graph, "test_ops:counter", JsonValue::Null);
    let reader = a_helper_reader_before_its_setup(&mut graph);
    link(&mut graph, (&counter, "result"), (&reader, "in1"));
    let added = every_node_of(&graph);

    place_each_stateful_function_node_in_a_process_of_its_own(&mut graph, &added);

    assert_eq!(
        the_ran_compiled_graph_renders_on(&graph, &counter),
        None,
        "absent until its own helper has set up"
    );
    the_report_its_own_helper_notes_on(&graph, &counter).note_it_ran_compiled(true);
    assert_eq!(
        the_ran_compiled_graph_renders_on(&graph, &counter),
        Some(true)
    );
}

/// A node promoted after a crash shows how its reader ran it until its own
/// helper reports, then how its own helper runs it.
#[test]
fn a_node_promoted_out_of_its_reader_shows_how_its_own_helper_runs_it() {
    let OneIslandIntoOneReader {
        mut graph,
        remap,
        reader,
        ..
    } = one_island_into_one_reader_driven_in(ProcessExecution::Continuous { interval_ms: 25 });
    graph
        .traversal()
        .v(&remap)
        .first()
        .and_then(|node| node.get::<FunctionNodeRanCompiledComponent>())
        .expect("its reader's island attached the report")
        .0
        .note_it_ran_compiled(false);

    plan_the_promotion_of_a_function_node_out_of_its_readers_islands(
        &mut graph,
        &remap,
        &reader,
        "function node `remap` crashed its helper process during its call.",
        &NOTHING_REMOVED,
    )
    .unwrap();

    assert_eq!(
        the_ran_compiled_graph_renders_on(&graph, &remap),
        Some(false),
        "how its reader ran it, until its own helper reports"
    );
    the_report_its_own_helper_notes_on(&graph, &remap).note_it_ran_compiled(true);
    assert_eq!(
        the_ran_compiled_graph_renders_on(&graph, &remap),
        Some(true)
    );
}

/// A graph resolving `lfo` and `mix` with no state, and `accumulate`, which
/// carries one and reads `x`.
fn a_graph_resolving_a_stateful_function_node_type_with_an_input() -> Graph {
    let mut accumulate = a_function_node_type("test_ops:accumulate", &["x"], &["result"]);
    accumulate.function_node_state_fields = vec!["sum".to_string()];
    a_graph_resolving_these_function_node_types([
        a_function_node_type("test_ops:lfo", &[], &["result"]),
        a_function_node_type("test_ops:mix", &["a", "b"], &["result"]),
        accumulate,
    ])
}

/// A loop of function nodes through a stateful node closes through that
/// node's own helper, as a loop through a class node does: the stateful node
/// reads `mix` evaluated in its own helper, `mix` reads the stateful node's
/// last value at a port, and no island holds the loop.
///
/// Mental-revert: holding the stateful node inside its readers' islands
/// refuses the link closing the loop, naming the cycle.
#[test]
fn a_loop_through_a_stateful_node_closes_through_its_own_helper() {
    let mut graph = a_graph_resolving_a_stateful_function_node_type_with_an_input();
    let lfo = add_a_node(&mut graph, "test_ops:lfo", JsonValue::Null);
    let mix = add_a_node(&mut graph, "test_ops:mix", JsonValue::Null);
    let accumulate = add_a_node(&mut graph, "test_ops:accumulate", JsonValue::Null);
    let reader = a_helper_reader_before_its_setup(&mut graph);
    link(&mut graph, (&lfo, "result"), (&mix, "a"));
    let accumulate_into_mix = link(&mut graph, (&accumulate, "result"), (&mix, "b"));
    let closing_the_loop = link(&mut graph, (&mix, "result"), (&accumulate, "x"));
    let into_the_reader = link(&mut graph, (&mix, "result"), (&reader, "in1"));
    let added = every_node_of(&graph);

    assert_eq!(
        the_refusal_of_a_commit(
            &graph,
            &added,
            &[],
            &[
                accumulate_into_mix.clone(),
                closing_the_loop.clone(),
                into_the_reader.clone()
            ],
            &[]
        ),
        None
    );
    place_each_stateful_function_node_in_a_process_of_its_own(&mut graph, &added);

    assert!(is_promoted_with_the_stateful_interval(&graph, &accumulate));
    assert_eq!(
        how_a_link_is_wired(&graph, &accumulate_into_mix).unwrap(),
        HowALinkIsWired::ThroughAChannelReadByTheReaderOfItsFunctionNodeIsland
    );
    for link_out_of_mix in [&closing_the_loop, &into_the_reader] {
        let island = the_island_feeding_a_link(&graph, link_out_of_mix).unwrap();
        let island_nodes: Vec<&str> = island["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|island_node| island_node["node"].as_str().unwrap())
            .collect();
        assert_eq!(
            island_nodes,
            [lfo.as_str(), mix.as_str()],
            "the island feeding {link_out_of_mix} holds `lfo` and `mix`, never the stateful node"
        );
    }
}
