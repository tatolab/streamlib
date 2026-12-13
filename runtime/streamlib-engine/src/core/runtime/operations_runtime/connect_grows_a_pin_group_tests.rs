// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node type's pin group repeats a slot of ports on each node: as many as its count input, the
//! input named after the group, says, and never fewer than reach the last linked slot; a node
//! holding no count holds as many as its links and its slots' values reach, with no empty slot
//! past them. A count that leaves out a linked slot is refused.

use std::sync::Arc;

use serde_json::{Value, json};
use streamlib_runtime_client_contract::local_api_wire_contract::PinGroupSlotOnTheWire;

use super::connect_on_a_test_thread::{
    connect_a_link_of_a_saved_graph_on_this_thread, connect_on_this_thread,
};
use crate::core::compiler::Compiler;
use crate::core::descriptors::{
    DeclaredPinType, NodeClassImportPath, NodeClassShortName, NodeDescriptor, PinDeclaration,
    PinGroupDescriptor, PinLinkOutcome, PinLinkRefusal, PinLinkVerdict, PinType, PortDescriptor,
};
use crate::core::graph::{InputLinkPortRef, LinkUniqueId, NodeRunId, OutputLinkPortRef};
use crate::core::nodes::{NODE_REGISTRY, NodeSpec};
use crate::core::{Error, PortDirection};

const FLOAT_SOURCE: &str = "PinGroupFloatSource";
const LAYER_MIXER: &str = "PinGroupLayerMixer";
const PASS_EACH_THROUGH: &str = "PinGroupPassEachThrough";
const TAPS: &str = "PinGroupTaps";

fn class_path(class_name: &str) -> NodeClassImportPath {
    NodeClassImportPath::new(format!("{}::{class_name}", module_path!())).unwrap()
}

fn a_records_port(name: &str, pin_type: DeclaredPinType) -> PortDescriptor {
    PortDescriptor::new(
        name,
        name,
        true,
        PinDeclaration {
            pin_type,
            ..PinDeclaration::exactly(PinType::Float { exact_size: None })
        },
    )
}

fn a_float_port(name: &str) -> PortDescriptor {
    PortDescriptor::new(
        name,
        name,
        true,
        PinDeclaration::exactly(PinType::Float { exact_size: None }),
    )
}

fn a_node_type(class_name: &str) -> NodeDescriptor {
    NodeDescriptor::new(
        NodeClassShortName::new(class_name).unwrap(),
        class_path(class_name),
        "a fixture",
    )
}

fn register_the_pin_group_fixture_node_types() {
    static REGISTERED_ONCE_PER_PROCESS: std::sync::Once = std::sync::Once::new();
    REGISTERED_ONCE_PER_PROCESS.call_once(|| {
        for descriptor in [
            a_node_type(FLOAT_SOURCE).with_output(a_float_port("value")),
            a_node_type(LAYER_MIXER)
                .with_output(a_float_port("mixed"))
                .with_pin_group(PinGroupDescriptor::new(
                    "layers",
                    "each layer mixed",
                    vec![a_float_port("layer")],
                    Vec::new(),
                )),
            a_node_type(PASS_EACH_THROUGH).with_pin_group(PinGroupDescriptor::new(
                "lanes",
                "each lane passed through",
                vec![a_records_port("in", DeclaredPinType::Any)],
                vec![a_records_port(
                    "out",
                    DeclaredPinType::SameAsInput {
                        input_port_name: "in".to_owned(),
                    },
                )],
            )),
            a_node_type(TAPS).with_pin_group(PinGroupDescriptor::new(
                "taps",
                "each tap",
                Vec::new(),
                vec![a_float_port("tap")],
            )),
        ] {
            NODE_REGISTRY
                .register_descriptor_only(descriptor)
                .expect("register the fixture descriptor");
        }
    });
}

fn a_node_with_values(
    compiler: &Compiler,
    class_name: &str,
    values: serde_json::Map<String, Value>,
) -> NodeRunId {
    compiler.scope(|graph, _tx| {
        graph
            .traversal_mut()
            .add_v(
                NodeSpec::new(class_path(class_name), Value::Null)
                    .with_input_values_and_studio_fields(values, serde_json::Map::new()),
            )
            .expect("the node is named")
            .first()
            .expect("the node is created")
            .id
            .clone()
    })
}

fn a_node_of(compiler: &Compiler, class_name: &str) -> NodeRunId {
    a_node_with_values(compiler, class_name, serde_json::Map::new())
}

/// The names of the ports of `direction` node `node` holds.
fn the_ports_of(compiler: &Compiler, node: &NodeRunId, direction: PortDirection) -> Vec<String> {
    compiler.scope(|graph, _tx| {
        graph
            .traversal()
            .v(node)
            .first()
            .expect("the node is held")
            .ports
            .on(direction)
            .iter()
            .map(|port| port.name.clone())
            .collect()
    })
}

fn a_link(compiler: &Arc<Compiler>, from: &NodeRunId, to: &NodeRunId, input: &str) -> LinkUniqueId {
    connect_on_this_thread(
        compiler,
        OutputLinkPortRef::new(from.clone(), "value"),
        InputLinkPortRef::new(to.clone(), input),
    )
    .expect("a Float links into a Float slot")
}

/// Take `link` out of the graph, as the commit after a disconnect does.
fn take_out(compiler: &Compiler, link: &LinkUniqueId) {
    compiler.scope(|graph, _tx| {
        graph.traversal_mut().e(link).drop();
    });
}

fn holding_the_count(count: usize) -> serde_json::Map<String, Value> {
    serde_json::Map::from_iter([("layers".to_owned(), json!(count))])
}

/// Mental-revert: with an empty slot held past the last linked one, the mixer just placed holds
/// one slot, and a link into slot 0 grows it to two.
#[test]
fn a_node_just_placed_holds_no_slot_and_a_link_grows_its_group_to_the_slot_alone() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_of(&compiler, LAYER_MIXER);
    assert_eq!(
        the_ports_of(&compiler, &mixer, PortDirection::Input),
        ["layers"],
        "a node just placed holds its count input and no slot"
    );

    let first = a_node_of(&compiler, FLOAT_SOURCE);
    a_link(&compiler, &first, &mixer, "layers.0.layer");

    assert_eq!(
        the_ports_of(&compiler, &mixer, PortDirection::Input),
        ["layers", "layers.0.layer"]
    );
}

/// Mental-revert: without the count read, the mixer holds only the one slot its link reaches.
#[test]
fn a_group_holds_as_many_slots_as_its_count_says_each_unwired() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_with_values(&compiler, LAYER_MIXER, holding_the_count(3));
    let first = a_node_of(&compiler, FLOAT_SOURCE);

    a_link(&compiler, &first, &mixer, "layers.0.layer");

    assert_eq!(
        the_ports_of(&compiler, &mixer, PortDirection::Input),
        [
            "layers",
            "layers.0.layer",
            "layers.1.layer",
            "layers.2.layer"
        ]
    );
}

/// Mental-revert: with the count followed from the links alone, taking out the second slot's
/// link gives that slot back though the count holds it.
#[test]
fn taking_out_a_link_leaves_the_slot_its_count_holds() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_with_values(&compiler, LAYER_MIXER, holding_the_count(2));
    let first = a_node_of(&compiler, FLOAT_SOURCE);
    let second = a_node_of(&compiler, FLOAT_SOURCE);
    a_link(&compiler, &first, &mixer, "layers.0.layer");
    let into_the_second_slot = a_link(&compiler, &second, &mixer, "layers.1.layer");

    take_out(&compiler, &into_the_second_slot);

    assert_eq!(
        the_ports_of(&compiler, &mixer, PortDirection::Input),
        ["layers", "layers.0.layer", "layers.1.layer"]
    );
}

/// A node saved before groups stored their count opens with as many slots as its links and its
/// slots' values reach. Mental-revert: without the values read, the mixer holds no slot and its
/// saved value on slot 1 is lost from view.
#[test]
fn a_node_holding_no_count_holds_as_many_slots_as_its_slots_values_reach() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_with_values(
        &compiler,
        LAYER_MIXER,
        serde_json::Map::from_iter([("layers.1.layer".to_owned(), json!(0.5))]),
    );

    assert_eq!(
        the_ports_of(&compiler, &mixer, PortDirection::Input),
        ["layers", "layers.0.layer", "layers.1.layer"]
    );
}

/// A saved graph's links reach their slots in any order, so a link into a slot past the last
/// grows the group to hold it.
#[test]
fn a_saved_graphs_link_into_a_later_slot_grows_the_group_to_it() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_of(&compiler, LAYER_MIXER);
    let source = a_node_of(&compiler, FLOAT_SOURCE);

    connect_a_link_of_a_saved_graph_on_this_thread(
        &compiler,
        OutputLinkPortRef::new(source, "value"),
        InputLinkPortRef::new(mixer.clone(), "layers.2.layer"),
    )
    .expect("a saved link into slot 2 grows the group");

    assert_eq!(
        the_ports_of(&compiler, &mixer, PortDirection::Input),
        [
            "layers",
            "layers.0.layer",
            "layers.1.layer",
            "layers.2.layer"
        ]
    );
}

/// A slot holding an input and an output that follows the input's type: each slot's output
/// follows its own slot's input.
#[test]
fn a_slots_output_follows_the_input_of_its_own_slot() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let lanes = a_node_with_values(
        &compiler,
        PASS_EACH_THROUGH,
        serde_json::Map::from_iter([("lanes".to_owned(), json!(2))]),
    );
    let source = a_node_of(&compiler, FLOAT_SOURCE);
    a_link(&compiler, &source, &lanes, "lanes.0.in");

    let followed = compiler.scope(|graph, _tx| {
        let node = graph
            .traversal()
            .v(&lanes)
            .first()
            .expect("the node is held");
        ["lanes.0.out", "lanes.1.out"].map(|output| {
            match node
                .ports
                .output_named(output)
                .and_then(|port| port.declared_pin_type.as_ref())
                .map(|declared| &declared.pin_type)
            {
                Some(DeclaredPinType::SameAsInput { input_port_name }) => input_port_name.clone(),
                other => panic!("`{output}` follows an input, not {other:?}"),
            }
        })
    });

    assert_eq!(followed, ["lanes.0.in", "lanes.1.in"]);
}

/// Mental-revert: without the count input read, the node holds no slot.
#[test]
fn an_output_group_holds_as_many_slots_as_its_count_input_says() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let no_tap = a_node_of(&compiler, TAPS);
    let three_taps = a_node_with_values(
        &compiler,
        TAPS,
        serde_json::Map::from_iter([("taps".to_owned(), json!(3))]),
    );

    assert!(the_ports_of(&compiler, &no_tap, PortDirection::Output).is_empty());
    assert_eq!(
        the_ports_of(&compiler, &three_taps, PortDirection::Output),
        ["taps.0.tap", "taps.1.tap", "taps.2.tap"]
    );
    assert_eq!(
        the_ports_of(&compiler, &three_taps, PortDirection::Input),
        ["taps"],
        "the count is an input of the group's name"
    );
}

#[test]
fn a_count_leaving_out_a_linked_slot_is_refused_naming_it() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let taps = a_node_with_values(
        &compiler,
        TAPS,
        serde_json::Map::from_iter([("taps".to_owned(), json!(3))]),
    );
    let mixer = a_node_of(&compiler, LAYER_MIXER);
    connect_on_this_thread(
        &compiler,
        OutputLinkPortRef::new(taps.clone(), "taps.2.tap"),
        InputLinkPortRef::new(mixer, "layers.0.layer"),
    )
    .expect("a tap links into a layer");

    let refused = compiler.scope(|graph, _tx| {
        graph.refuse_a_slot_count_leaving_out_a_linked_slot(&taps, "taps", Some(&json!(2)))
    });

    let words = match refused {
        Err(Error::Configuration(words)) => words,
        other => panic!("a count leaving out slot 2 is refused, not {other:?}"),
    };
    assert!(words.contains("a link reaches its slot 2"), "{words}");
    compiler
        .scope(|graph, _tx| {
            graph.refuse_a_slot_count_leaving_out_a_linked_slot(&taps, "taps", Some(&json!(3)))
        })
        .expect("a count holding the linked slot is taken");
}

#[test]
fn a_pin_group_named_with_the_slot_separator_is_refused_at_registration() {
    let refused = NODE_REGISTRY.register_descriptor_only(
        a_node_type("PinGroupNamedWithADot").with_pin_group(PinGroupDescriptor::new(
            "lay.ers",
            "",
            vec![a_float_port("layer")],
            Vec::new(),
        )),
    );

    let words = refused
        .expect_err("a dot separates a slot's index")
        .to_string();
    assert!(words.contains("lay.ers"), "{words}");
}

/// Mental-revert: without the slot rendered, `graph` serves the slot's ports as any other.
#[test]
fn graph_names_the_group_and_slot_of_each_slot_port() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_of(&compiler, LAYER_MIXER);
    let source = a_node_of(&compiler, FLOAT_SOURCE);
    a_link(&compiler, &source, &mixer, "layers.0.layer");

    let rendered = compiler.scope(|graph, _tx| {
        crate::core::json_schema::GraphNodeOutput::from(
            graph
                .traversal()
                .v(&mixer)
                .first()
                .expect("the node is held"),
        )
    });

    let first_slot = rendered
        .ports
        .inputs
        .iter()
        .find(|port| port.name == "layers.0.layer")
        .expect("the linked slot is served");
    assert_eq!(
        first_slot.pin_group_slot,
        Some(PinGroupSlotOnTheWire {
            group: "layers".to_owned(),
            slot: 0,
            pin: "layer".to_owned(),
        })
    );
    let mixed = rendered
        .ports
        .outputs
        .iter()
        .find(|port| port.name == "mixed")
        .expect("the declared output is served");
    assert_eq!(mixed.pin_group_slot, None, "a port of no group names none");
}

/// Mental-revert: without the count marked, `graph` serves a node of no slot's count input as
/// a plain integer input, which a reader can tell apart only by describing the node type.
#[test]
fn graph_marks_the_count_input_of_each_group_even_while_it_holds_no_slot() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_of(&compiler, LAYER_MIXER);

    let rendered = compiler.scope(|graph, _tx| {
        crate::core::json_schema::GraphNodeOutput::from(
            graph
                .traversal()
                .v(&mixer)
                .first()
                .expect("the node is held"),
        )
    });

    let counts: Vec<(&str, Option<&str>)> = rendered
        .ports
        .inputs
        .iter()
        .map(|port| (port.name.as_str(), port.counts_the_pin_group.as_deref()))
        .collect();
    assert_eq!(counts, [("layers", Some("layers"))]);
    assert!(
        rendered
            .ports
            .outputs
            .iter()
            .all(|port| port.counts_the_pin_group.is_none()),
        "no output counts a group"
    );
}

/// A group's count is set as a value alone: the number of slots never follows a wire, so a link
/// into the count is refused as taking no wire, by `connect` and by a check of the link alike,
/// and leaves the node as it was.
///
/// Mental-revert: judging the count by the one rule alone takes the link, which connects and
/// changes no slot.
#[test]
fn a_link_into_a_groups_count_is_refused_as_taking_no_wire() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_of(&compiler, LAYER_MIXER);
    let source = a_node_of(&compiler, FLOAT_SOURCE);
    let into_the_count = || {
        (
            OutputLinkPortRef::new(source.clone(), "value"),
            InputLinkPortRef::new(mixer.clone(), "layers"),
        )
    };
    let takes_no_wire = |refusal: &PinLinkRefusal| {
        matches!(
            refusal,
            PinLinkRefusal::InputTakesNoWire { input_name, .. } if input_name == "layers"
        )
    };

    let (from, to) = into_the_count();
    match super::the_verdict_connect_takes_on_a_link(&compiler, from, to) {
        Err(Error::PinLinkRefused(refusal)) if takes_no_wire(&refusal) => {}
        other => panic!("a check of the link refuses it as taking no wire: {other:?}"),
    }

    let (from, to) = into_the_count();
    match connect_on_this_thread(&compiler, from, to) {
        Err(Error::PinLinkRefused(refusal)) if takes_no_wire(&refusal) => {}
        other => panic!("connect refuses the link as taking no wire: {other:?}"),
    }
    assert_eq!(
        the_ports_of(&compiler, &mixer, PortDirection::Input),
        ["layers"],
        "the node holds no slot"
    );

    let to_judge = compiler.scope(|graph, _tx| {
        let descriptor = graph
            .node_types_this_project_resolves()
            .descriptor(&class_path(LAYER_MIXER))
            .expect("the fixture's node type is registered");
        super::ANodeTypesPortToJudge::of(
            descriptor.node_class_import_path,
            descriptor.inputs.into(),
            "layers",
            None,
        )
    });
    let verdicts = super::the_verdicts_connect_takes_on_links_with_node_types_ports(
        &compiler,
        super::ALinkEndTheGraphHolds::Output(OutputLinkPortRef::new(source.clone(), "value")),
        vec![to_judge],
    )
    .expect("the held end's port name casts");
    let [verdict] = verdicts.as_slice() else {
        panic!("one verdict for the one port: {verdicts:?}");
    };
    match verdict {
        Err(Error::PinLinkRefused(refusal)) if takes_no_wire(refusal) => {}
        other => panic!("a check of the link into a node type's count refuses it: {other:?}"),
    }
}

/// A link a saved graph holds into a group's count is kept, so the graph opens, and changes no
/// slot.
///
/// Mental-revert: judging a saved graph's link into the count as one made now refuses it, and
/// the whole graph fails to open.
#[test]
fn a_saved_graphs_link_into_a_groups_count_is_kept_and_changes_no_slot() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_with_values(&compiler, LAYER_MIXER, holding_the_count(1));
    let source = a_node_of(&compiler, FLOAT_SOURCE);

    connect_a_link_of_a_saved_graph_on_this_thread(
        &compiler,
        OutputLinkPortRef::new(source, "value"),
        InputLinkPortRef::new(mixer.clone(), "layers"),
    )
    .and_then(super::ALinkConnectedOrSetAside::connected)
    .expect("a saved graph's link into the count is kept");

    assert_eq!(
        the_ports_of(&compiler, &mixer, PortDirection::Input),
        ["layers", "layers.0.layer"]
    );
}

/// `graph` and `describe_node_types` both say a group's count takes no wire, and each slot's
/// input still does.
///
/// Mental-revert: rendering the count by the one rule alone says it takes one.
#[test]
fn graph_and_describe_say_a_groups_count_takes_no_wire() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_with_values(&compiler, LAYER_MIXER, holding_the_count(1));

    let rendered = compiler.scope(|graph, _tx| {
        crate::core::json_schema::GraphNodeOutput::from(
            graph
                .traversal()
                .v(&mixer)
                .first()
                .expect("the node is held"),
        )
    });
    let takes_a_wire: Vec<(&str, Option<bool>)> = rendered
        .ports
        .inputs
        .iter()
        .map(|port| (port.name.as_str(), port.takes_a_wire))
        .collect();
    assert_eq!(
        takes_a_wire,
        [("layers", Some(false)), ("layers.0.layer", Some(true))]
    );

    let described = crate::core::nodes::NodeTypePortsDescribedOnTheWire::of(
        &NODE_REGISTRY
            .descriptor(&class_path(LAYER_MIXER))
            .expect("the fixture is registered"),
    );
    let takes_a_wire: Vec<(&str, bool)> = described
        .inputs
        .iter()
        .chain(described.pin_groups.iter().flat_map(|group| &group.inputs))
        .map(|input| (input.port.name.as_str(), input.takes_a_wire))
        .collect();
    assert_eq!(takes_a_wire, [("layers", false), ("layer", true)]);
}

#[test]
fn describe_node_types_lists_each_group_with_its_slots_pins_and_its_count_input() {
    register_the_pin_group_fixture_node_types();
    let descriptor = NODE_REGISTRY
        .descriptor(&class_path(TAPS))
        .expect("the fixture is registered");

    let described = crate::core::nodes::NodeTypePortsDescribedOnTheWire::of(&descriptor);

    let [group] = described.pin_groups.as_slice() else {
        panic!("one group: {:?}", described.pin_groups);
    };
    assert_eq!(group.name, "taps");
    assert_eq!(
        group
            .outputs
            .iter()
            .map(|port| port.name.as_str())
            .collect::<Vec<_>>(),
        ["tap"]
    );
    assert_eq!(
        described
            .inputs
            .iter()
            .map(|input| input.port.name.as_str())
            .collect::<Vec<_>>(),
        ["taps"],
        "the count is listed among the inputs, and no slot's port is"
    );
    let mixer = crate::core::nodes::NodeTypePortsDescribedOnTheWire::of(
        &NODE_REGISTRY
            .descriptor(&class_path(LAYER_MIXER))
            .expect("the fixture is registered"),
    );
    assert_eq!(
        mixer
            .inputs
            .iter()
            .map(|input| input.port.name.as_str())
            .collect::<Vec<_>>(),
        ["layers"],
        "a group of wired inputs holds its count in an input too"
    );
}

/// Mental-revert: without the facts store reshaped, a grown output has no entry, and a node
/// stating facts on it is told the node declares no such port.
#[test]
fn a_grown_output_slot_carries_stream_facts_and_a_given_back_one_does_not() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let taps = a_node_with_values(
        &compiler,
        TAPS,
        serde_json::Map::from_iter([("taps".to_owned(), json!(3))]),
    );

    let no_entry = |port: &str| {
        compiler.scope(|graph, _tx| {
            let node = graph
                .traversal()
                .v(&taps)
                .first()
                .expect("the node is held");
            node.stream_facts_of_output_ports()
                .replace_facts_of(
                    port,
                    crate::core::descriptors::PortStreamFacts::Packets(Default::default()),
                )
                .err()
                .is_some_and(|refused| refused.to_string().contains("no output port"))
        })
    };
    assert!(
        !no_entry("taps.2.tap"),
        "a grown slot's output has an entry"
    );
    assert!(no_entry("taps.3.tap"), "a slot not held has none");
}

/// Mental-revert: without the grown slot given back, a check of a link into slot 3 leaves the
/// mixer holding five slots.
#[test]
fn a_check_of_a_link_into_a_later_slot_judges_it_as_connect_does_and_changes_nothing() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let mixer = a_node_of(&compiler, LAYER_MIXER);
    let source = a_node_of(&compiler, FLOAT_SOURCE);

    super::the_verdict_connect_takes_on_a_link(
        &compiler,
        OutputLinkPortRef::new(source, "value"),
        InputLinkPortRef::new(mixer.clone(), "layers.3.layer"),
    )
    .expect("a Float into a Float slot connects");

    assert_eq!(
        the_ports_of(&compiler, &mixer, PortDirection::Input),
        ["layers"]
    );
}

/// A check of a link into a slot of a node type no node has yet judges it as connect would once
/// a node of the type is placed, growing the group to the slot, and leaves no node placed.
/// Mental-revert: name the port before growing the group, and the slot a node just placed does
/// not hold is refused as not found on the type.
#[test]
fn a_check_of_a_link_into_a_slot_of_a_node_type_grows_its_group_as_connect_does() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let source = a_node_of(&compiler, FLOAT_SOURCE);
    let to_judge = compiler.scope(|graph, _tx| {
        let descriptor = graph
            .node_types_this_project_resolves()
            .descriptor(&class_path(LAYER_MIXER))
            .expect("the fixture's node type is registered");
        super::ANodeTypesPortToJudge::of(
            descriptor.node_class_import_path,
            descriptor.inputs.into(),
            "layers.2.layer",
            None,
        )
    });

    let verdicts = super::the_verdicts_connect_takes_on_links_with_node_types_ports(
        &compiler,
        super::ALinkEndTheGraphHolds::Output(OutputLinkPortRef::new(source, "value")),
        vec![to_judge],
    )
    .expect("the held end's port name casts");

    let [verdict] = verdicts.as_slice() else {
        panic!("one verdict for the one port: {verdicts:?}");
    };
    assert!(
        matches!(
            verdict,
            Ok(Some(PinLinkVerdict {
                outcome: PinLinkOutcome::Connects,
                ..
            }))
        ),
        "a Float into a Float slot connects: {verdict:?}"
    );
    assert_eq!(
        compiler.scope(|graph, _tx| graph.traversal().v(()).iter().count()),
        1,
        "the node held for the check is dropped"
    );
}

/// A count taken off leaves the node holding as many slots as its links reach, so none is left
/// out. Mental-revert: with a cleared count read as 1, slot 2's link is refused.
#[test]
fn clearing_a_count_is_taken_and_holds_every_linked_slot() {
    register_the_pin_group_fixture_node_types();
    let compiler = Arc::new(Compiler::new());
    let taps = a_node_with_values(
        &compiler,
        TAPS,
        serde_json::Map::from_iter([("taps".to_owned(), json!(3))]),
    );
    let mixer = a_node_of(&compiler, LAYER_MIXER);
    connect_on_this_thread(
        &compiler,
        OutputLinkPortRef::new(taps.clone(), "taps.2.tap"),
        InputLinkPortRef::new(mixer, "layers.0.layer"),
    )
    .expect("a tap links into a layer");

    let refused = compiler.scope(|graph, _tx| {
        graph.refuse_a_slot_count_leaving_out_a_linked_slot(&taps, "taps", None)
    });

    assert!(refused.is_ok(), "{refused:?}");
}

#[test]
fn a_later_slots_value_renders_under_pins_and_no_config_field() {
    register_the_pin_group_fixture_node_types();
    let compiler = Compiler::new();
    let inputs_and_settings = compiler.scope(|graph, _tx| {
        crate::core::json_schema::InputsAndSettingsOfANodeType::of(
            graph.node_types_this_project_resolves(),
            &class_path(LAYER_MIXER),
        )
    });

    assert!(!inputs_and_settings.is_a_settings_value("layers.2.layer"));
    assert!(
        inputs_and_settings.is_a_settings_value("layers.2.gain"),
        "no pin of the slot is so named"
    );
}

#[test]
fn a_port_named_as_a_slots_port_is_refused_at_registration() {
    let refused = NODE_REGISTRY.register_descriptor_only(
        a_node_type("PinGroupShadowedPort")
            .with_input(a_float_port("layers.1.layer"))
            .with_pin_group(PinGroupDescriptor::new(
                "layers",
                "",
                vec![a_float_port("layer")],
                Vec::new(),
            )),
    );

    let words = refused
        .expect_err("the port would be read as slot 1's")
        .to_string();
    assert!(
        words.contains("named as a port of one of its slots"),
        "{words}"
    );
}

#[test]
fn a_pin_following_an_input_of_one_slot_by_its_slots_name_is_refused_at_registration() {
    let refused = NODE_REGISTRY.register_descriptor_only(
        a_node_type("PinGroupFollowingSlotZero").with_pin_group(PinGroupDescriptor::new(
            "lanes",
            "",
            vec![a_records_port("in", DeclaredPinType::Any)],
            vec![a_records_port(
                "out",
                DeclaredPinType::SameAsInput {
                    input_port_name: "lanes.0.in".to_owned(),
                },
            )],
        )),
    );

    let words = refused
        .expect_err("each slot would follow slot 0")
        .to_string();
    assert!(words.contains("follows `lanes.0.in`"), "{words}");
}
