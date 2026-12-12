// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An `edit_pin_group` taking out a middle element of a pin group, over a real engine: the later
//! element's link moves down in the same transaction, in the saved document and in the stream's
//! graph, the node holds one element fewer and no empty one, and one undo puts every link back
//! in its element. A disconnect alone leaves its element in place, unwired.

use streamlib::sdk::descriptors::{
    NodeClassImportPath, NodeClassShortName, PinDeclaration, PinGroupDescriptor, PinType,
    PortDescriptor,
};

use super::*;

const SOURCE_TYPE: &str = "pin_group_edit_test:Source";
const MIXER_TYPE: &str = "pin_group_edit_test:Mixer";
const MIXER_UUID: &str = "4d4d4d4d-4d4d-4d4d-8d4d-4d4d4d4d4d4d";
const SOURCE_UUIDS: [&str; 3] = [
    "5e5e5e5e-5e5e-4e5e-8e5e-5e5e5e5e5e50",
    "5e5e5e5e-5e5e-4e5e-8e5e-5e5e5e5e5e51",
    "5e5e5e5e-5e5e-4e5e-8e5e-5e5e5e5e5e52",
];

fn a_float_port(name: &str) -> PortDescriptor {
    PortDescriptor::new(
        name,
        "",
        true,
        PinDeclaration::exactly(PinType::Float { exact_size: None }),
    )
    .with_delivery_profile("newest")
}

fn a_node_type(node_type: &str) -> NodeDescriptor {
    let node_type = NodeClassImportPath::new(node_type).expect("a node type");
    let short_name = node_type.as_str().rsplit(':').next().expect("a short name");
    NodeDescriptor::new(
        NodeClassShortName::new(short_name).expect("a short name"),
        node_type,
        "a fixture",
    )
}

fn the_pin_group_edit_node_types_registered() {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        for descriptor in [
            a_node_type(SOURCE_TYPE).with_output(a_float_port("value")),
            a_node_type(MIXER_TYPE).with_pin_group(PinGroupDescriptor::new(
                "layers",
                "each layer mixed",
                vec![a_float_port("layer")],
                Vec::new(),
            )),
        ] {
            NODE_REGISTRY
                .register_descriptor_only(descriptor)
                .expect("each pin group edit node type is registered here alone");
        }
    });
}

/// Three sources, each linked into one slot of the mixer's `layers`.
fn a_project_whose_mixer_has_three_linked_slots() -> ProjectWithGraphDocuments {
    the_pin_group_edit_node_types_registered();
    let mut nodes = vec![json!({ "id": MIXER_UUID, "name": "mixer", "type": MIXER_TYPE })];
    let mut links = Vec::new();
    for (slot, source) in SOURCE_UUIDS.iter().enumerate() {
        nodes.push(json!({ "id": source, "name": format!("s{slot}"), "type": SOURCE_TYPE }));
        links.push(json!({
            "source": { "node": source, "port": "value" },
            "target": { "node": MIXER_UUID, "port": format!("layers.{slot}.layer") },
        }));
    }
    ProjectWithGraphDocuments::holding(json!({
        "comp": "main", "nodes": nodes, "links": links,
    }))
}

/// The names of the inputs of the mixer in `graph`.
fn the_mixers_inputs_in(graph: &Value) -> Vec<String> {
    graph["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|node| node["id"] == MIXER_UUID)
        .map(|mixer| {
            mixer["ports"]["inputs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|input| input["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Mental-revert: with the gap a disconnect leaves closed, `s2` moves down into element 1.
#[tokio::test(flavor = "multi_thread")]
async fn a_disconnect_of_a_middle_element_leaves_it_in_place_unwired() {
    let engine = AnEngineRecordingItsStreamsInATemporaryStateDirectory::new();
    let project = a_project_whose_mixer_has_three_linked_slots();
    let project_id = engine.a_stream_loaded_from_its_graph_document(&project, "main");
    let stream = json!(project.stream_asset_of("main"));

    engine
        .the_answer_or_the_refusal_of(
            "disconnect",
            json!({
                "comp": stream,
                "source": { "node": SOURCE_UUIDS[1], "port": "value" },
                "target": { "node": MIXER_UUID, "port": "layers.1.layer" },
                "author": an_agent_named("alice"),
            }),
        )
        .await
        .expect("the disconnect applies");

    let live = engine.the_live_graph_of(&project_id);
    assert_eq!(
        links_by_node_name_in(&live),
        [
            "s0/value -> mixer/layers.0.layer",
            "s2/value -> mixer/layers.2.layer",
        ],
        "{live}"
    );
    assert_eq!(
        the_mixers_inputs_in(&live),
        [
            "layers",
            "layers.0.layer",
            "layers.1.layer",
            "layers.2.layer"
        ],
        "three elements and no empty one past them"
    );
}

/// Mental-revert: without the later element's link moved down, the count can't shrink past
/// `s2`'s element and the remove is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_remove_of_a_middle_element_moves_the_later_link_down_and_one_undo_puts_it_back() {
    let engine = AnEngineRecordingItsStreamsInATemporaryStateDirectory::new();
    let project = a_project_whose_mixer_has_three_linked_slots();
    let project_id = engine.a_stream_loaded_from_its_graph_document(&project, "main");
    let stream = json!(project.stream_asset_of("main"));
    let as_loaded = [
        "s0/value -> mixer/layers.0.layer",
        "s1/value -> mixer/layers.1.layer",
        "s2/value -> mixer/layers.2.layer",
    ];
    assert_eq!(
        links_by_node_name_in(&engine.the_live_graph_of(&project_id)),
        as_loaded
    );

    let applied = engine
        .the_answer_or_the_refusal_of(
            "transact",
            json!({
                "author": an_agent_named("alice"),
                "operations": [{
                    "operation": "edit_pin_group",
                    "comp": stream,
                    "node": MIXER_UUID,
                    "group": "layers",
                    "edit": { "kind": "remove", "element": 1 },
                }],
            }),
        )
        .await
        .expect("the remove applies");

    let removed = [
        "s0/value -> mixer/layers.0.layer",
        "s2/value -> mixer/layers.1.layer",
    ];
    assert_eq!(
        links_by_node_name_in(&project.the_graph_document_of("main")),
        removed
    );
    let live = engine.the_live_graph_of(&project_id);
    assert_eq!(links_by_node_name_in(&live), removed, "{live}");
    assert_eq!(
        the_mixers_inputs_in(&live),
        ["layers", "layers.0.layer", "layers.1.layer"],
        "two elements and no empty one past them"
    );

    let undone = tool_answer(
        &tool_call_result(
            engine.operations_on_the_loaded_streams(),
            "undo",
            json!({ "project_directory": project.path(), "author": an_agent_named("alice") }),
        )
        .await,
    )
    .expect("the undo applies");
    assert_eq!(undone["undoes"], applied["transaction"], "{undone}");
    let sorted = |mut links: Vec<String>| {
        links.sort();
        links
    };
    assert_eq!(
        sorted(links_by_node_name_in(
            &project.the_graph_document_of("main")
        )),
        as_loaded,
        "each link is back in its element"
    );
    let live = engine.the_live_graph_of(&project_id);
    assert_eq!(sorted(links_by_node_name_in(&live)), as_loaded);
    assert_eq!(
        the_mixers_inputs_in(&live),
        [
            "layers",
            "layers.0.layer",
            "layers.1.layer",
            "layers.2.layer"
        ]
    );
}
