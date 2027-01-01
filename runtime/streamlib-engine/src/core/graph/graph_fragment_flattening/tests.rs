// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::graph::graph_interface_resolution::{
    GRAPH_INPUT_NODE_TYPE, GRAPH_OUTPUT_NODE_TYPE,
};
use crate::core::graph::graph_variable_resolution::SET_VARIABLE_NODE_TYPE;
use streamlib_runtime_client_contract::local_api_wire_contract::NodeStateOnTheWire;

const LOOK_UUID: &str = "6f0a1c52-3d0e-4c1b-9a43-6a0c1f8f0a01";
const SOFT_UUID: &str = "6f0a1c52-3d0e-4c1b-9a43-6a0c1f8f0a02";
const BLUR_UUID: &str = "6f0a1c52-3d0e-4c1b-9a43-6a0c1f8f0a03";
const TINT_UUID: &str = "6f0a1c52-3d0e-4c1b-9a43-6a0c1f8f0a04";

const TINT_NODE_TYPE: &str = "looks.nodes:Tint";

/// A project that described `Tint`, whose `reads_radius_of` input alone holds a node reference.
fn node_types_describing_a_tint_that_reads_a_radius_by_reference() -> NodeTypesOneProjectResolves {
    let node_types = NodeTypesOneProjectResolves::new();
    let descriptor = crate::core::descriptors::NodeDescriptor::new(
        crate::core::descriptors::NodeClassShortName::new("Tint").unwrap(),
        crate::core::descriptors::NodeClassImportPath::new(TINT_NODE_TYPE).unwrap(),
        "fragment flattening test",
    )
    .with_input(
        crate::core::descriptors::PortDescriptor::new(
            "reads_radius_of",
            "",
            false,
            crate::core::descriptors::PinDeclaration::exactly(
                crate::core::descriptors::PinType::NodeReference {
                    referenced_node_type: None,
                    one_referrer_per_referenced_node: false,
                },
            ),
        )
        .with_input_mode(crate::core::descriptors::NodeInputMode::HandedToItsNode),
    )
    .with_input(
        crate::core::descriptors::PortDescriptor::of_a_pin_declared_or_not(
            "label_shaped_like_a_reference",
            "",
            false,
            None,
        )
        .with_input_mode(crate::core::descriptors::NodeInputMode::WireOrValue),
    );
    node_types
        .register_a_type_described_in_this_projects_node_interpreter(
            descriptor,
            crate::core::nodes::HowANodeOfADescribedTypeRuns::AsANodeItsConstructorBuilds(
                Box::new(|_node| Err(Error::NotSupported("never constructed".into()))),
            ),
        )
        .expect("the type is described into the project");
    node_types
}

fn blur_then_tint_fragment() -> serde_json::Value {
    serde_json::json!({
        "nodes": [
            {"name": "source", "type": GRAPH_INPUT_NODE_TYPE,
             "input_values": {"port": "video", "pin_type": {"type": "texture"}}},
            {"id": BLUR_UUID, "name": "blur", "type": "looks.nodes:Blur",
             "input_values": {"radius": 8}},
            {"id": TINT_UUID, "name": "tint", "type": TINT_NODE_TYPE,
             "input_values": {
                 "reads_radius_of": {"node": "blur"},
                 "label_shaped_like_a_reference": {"node": "blur"},
             }},
            {"name": "out", "type": GRAPH_OUTPUT_NODE_TYPE,
             "input_values": {"port": "video", "pin_type": {"type": "texture"}}},
        ],
        "links": [
            {"source": {"node": "source", "port": "value"},
             "target": {"node": BLUR_UUID, "port": "video"}},
            {"source": {"node": "blur", "port": "video_out"},
             "target": {"node": "tint", "port": "video"}},
            {"source": {"node": "tint", "port": "video_out"},
             "target": {"node": "out", "port": "value"}},
        ],
    })
}

fn a_camera_through_look_holding_soft_into_a_display() -> serde_json::Value {
    serde_json::json!({
        "nodes": [
            {"name": "camera", "type": "tatolab.camera:CameraSource"},
            {"id": LOOK_UUID, "name": "look", "type": "looks.generators:look",
             "studio": {"x": 40},
             "fragment": {
                 "nodes": [
                     {"name": "source", "type": GRAPH_INPUT_NODE_TYPE,
                      "input_values": {"port": "video", "pin_type": {"type": "texture"}}},
                     {"id": SOFT_UUID, "name": "soft",
                      "type": "looks.generators:blur_then_tint",
                      "input_values": {"radius": 8},
                      "fragment": blur_then_tint_fragment()},
                     {"name": "out", "type": GRAPH_OUTPUT_NODE_TYPE,
                      "input_values": {"port": "video", "pin_type": {"type": "texture"}}},
                 ],
                 "links": [
                     {"source": {"node": "source", "port": "value"},
                      "target": {"node": SOFT_UUID, "port": "video"}},
                     {"source": {"node": "soft", "port": "video"},
                      "target": {"node": "out", "port": "value"}},
                 ],
             }},
            {"name": "display", "type": "tatolab.display:Display"},
        ],
        "links": [
            {"source": {"node": "camera", "port": "video"},
             "target": {"node": LOOK_UUID, "port": "video"}},
            {"source": {"node": "look", "port": "video"},
             "target": {"node": "display", "port": "video"}},
        ],
    })
}

fn flattened(graph: serde_json::Value) -> Result<GraphSnapshotWithFragmentsFlattened> {
    GraphSnapshot::from_graph_document(graph).and_then(|graph| {
        graph.with_graph_fragments_flattened(
            &node_types_describing_a_tint_that_reads_a_radius_by_reference(),
        )
    })
}

fn link_named(source: (&str, &str), target: (&str, &str)) -> GraphSnapshotLink {
    GraphSnapshotLink {
        source: LinkPortRefOutput {
            node: source.0.to_string(),
            port: source.1.to_string(),
            member: None,
        },
        target: LinkPortRefOutput {
            node: target.0.to_string(),
            port: target.1.to_string(),
            member: None,
        },
    }
}

#[test]
fn a_nested_fragment_flattens_under_its_path_of_names_keeping_each_nodes_uuid() {
    let flattening =
        flattened(a_camera_through_look_holding_soft_into_a_display()).expect("flattens");
    let graph = &flattening.graph_the_runtime_runs;
    let names: Vec<&str> = graph.nodes.iter().map(|node| node.name.as_str()).collect();
    assert_eq!(
        names,
        ["camera", "display", "look/soft/blur", "look/soft/tint"]
    );
    assert_eq!(
        graph.nodes[2].id.map(|id| id.to_string()).as_deref(),
        Some(BLUR_UUID)
    );
    assert_eq!(
        graph.nodes[3].id.map(|id| id.to_string()).as_deref(),
        Some(TINT_UUID)
    );
    assert_eq!(
        graph.links,
        [
            link_named(("camera", "video"), ("look/soft/blur", "video")),
            link_named(("look/soft/tint", "video_out"), ("display", "video")),
            link_named(("look/soft/blur", "video_out"), ("look/soft/tint", "video")),
        ]
    );
    assert_eq!(
        flattening
            .fragments_as_drawn
            .fragment_names_flattened_and_cast(),
        HashSet::from(["look".to_string(), "look-soft".to_string()])
    );
}

#[test]
fn a_node_reference_inside_a_fragment_names_the_node_by_its_path_at_the_keys_its_schema_marks() {
    let flattening =
        flattened(a_camera_through_look_holding_soft_into_a_display()).expect("flattens");
    assert_eq!(
        serde_json::Value::Object(
            flattening.graph_the_runtime_runs.nodes[3]
                .input_values
                .clone()
        ),
        serde_json::json!({
            "reads_radius_of": {"node": "look/soft/blur"},
            "label_shaped_like_a_reference": {"node": "blur"},
        })
    );
}

#[test]
fn a_marked_node_reference_naming_a_node_outside_the_fragment_is_left_as_written() {
    let mut graph = a_camera_through_look_holding_soft_into_a_display();
    graph["nodes"][1]["fragment"]["nodes"][1]["fragment"]["nodes"][2]["input_values"]["reads_radius_of"] =
        serde_json::json!({"node": "camera"});
    let flattening = flattened(graph).expect("flattens");
    let tint = flattening
        .graph_the_runtime_runs
        .nodes
        .iter()
        .find(|node| node.name == "look/soft/tint")
        .expect("tint runs");
    assert_eq!(
        tint.input_values["reads_radius_of"],
        serde_json::json!({"node": "camera"})
    );
}

#[test]
fn a_set_variable_inside_a_fragment_names_its_referenced_node_by_its_path() {
    let mut graph = a_camera_through_look_holding_soft_into_a_display();
    graph["nodes"][1]["fragment"]["nodes"][1]["fragment"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "set-blur", "type": SET_VARIABLE_NODE_TYPE,
            "input_values": {"variable": "blur", "node_reference": {"node": "blur"}},
        }));
    let flattening = flattened(graph).expect("flattens");
    let setter = flattening
        .graph_the_runtime_runs
        .nodes
        .iter()
        .find(|node| node.name == "look/soft/set-blur")
        .expect("the setter is kept");
    assert_eq!(
        serde_json::Value::Object(setter.input_values.clone()),
        serde_json::json!({"variable": "blur", "node_reference": {"node": "look/soft/blur"}})
    );
}

#[test]
fn an_output_of_a_fragment_at_any_level_reads_the_running_port_its_graph_output_reads() {
    let fragments = flattened(a_camera_through_look_holding_soft_into_a_display())
        .expect("flattens")
        .fragments_as_drawn;
    let tint_out = LinkPortRefOutput {
        node: "look/soft/tint".to_string(),
        port: "video_out".to_string(),
        member: None,
    };
    for (fragment_uuid, fragment_path_of_names) in [(LOOK_UUID, "look"), (SOFT_UUID, "look/soft")] {
        assert_eq!(
            fragments
                .what_an_output_of_a_fragment_reads(fragment_uuid, "video")
                .expect("a fragment has the UUID")
                .expect("its Output reads a port"),
            WhatAnOutputOfAFragmentReads::TheRunningPort {
                fragment_path_of_names: fragment_path_of_names.to_string(),
                running_port: tint_out.clone(),
            },
        );
    }
    assert!(
        fragments
            .what_an_output_of_a_fragment_reads(BLUR_UUID, "video_out")
            .is_none(),
        "a running node is no fragment"
    );
    assert_eq!(
        fragments
            .what_an_output_of_a_fragment_reads(LOOK_UUID, "audio")
            .expect("a fragment has the UUID")
            .expect("an Output it does not declare is no failure"),
        WhatAnOutputOfAFragmentReads::NothingItDeclares {
            fragment_path_of_names: "look".to_string(),
            outputs_it_declares: vec!["video".to_string()],
        },
    );
}

#[test]
fn a_link_to_a_port_the_fragment_does_not_declare_is_refused_naming_the_ports_it_does() {
    let mut graph = a_camera_through_look_holding_soft_into_a_display();
    graph["links"][0]["target"]["port"] = serde_json::json!("audio");
    let refusal = flattened(graph).expect_err("refused").to_string();
    assert!(
        refusal.contains(
            "a link enters fragment `look` at `audio`, which its graph generator does not \
                 declare as an Input; its Inputs are: `video`"
        ),
        "{refusal}"
    );
}

#[test]
fn a_graph_holding_no_fragment_flattens_to_itself() {
    let graph = serde_json::json!({
        "nodes": [{"name": "camera", "type": "tatolab.camera:CameraSource"}],
    });
    let flattening = flattened(graph.clone()).expect("flattens");
    assert_eq!(
        flattening.graph_the_runtime_runs,
        GraphSnapshot::from_graph_document(graph).unwrap()
    );
    assert_eq!(
        flattening.fragments_as_drawn,
        GraphFragmentsAsDrawn::default()
    );
}

#[test]
fn a_key_inside_a_fragment_the_runtime_does_not_read_is_refused_naming_its_path() {
    let mut graph = a_camera_through_look_holding_soft_into_a_display();
    graph["nodes"][1]["fragment"]["nodes"][1]["fragment"]["nodes"][1]["color"] =
        serde_json::json!("red");
    let refusal = flattened(graph).expect_err("refused").to_string();
    assert!(
        refusal.contains("node `look/soft/blur` carries the key `color`"),
        "{refusal}"
    );
}

#[test]
fn a_fragment_written_as_its_graph_document_reads_back_unchanged() {
    let graph =
        GraphSnapshot::from_graph_document(a_camera_through_look_holding_soft_into_a_display())
            .unwrap()
            .with_a_uuid_minted_for_each_node_holding_none();
    let graph = GraphSnapshot {
        asset: Some(uuid::Uuid::new_v4()),
        ..graph
    };
    let document: serde_json::Value =
        serde_json::from_slice(&graph.graph_document_bytes().unwrap()).unwrap();
    assert_eq!(
        document["nodes"][1]["fragment"]["nodes"][1]["fragment"]["links"][1]["source"]["node"],
        serde_json::json!(BLUR_UUID)
    );
    assert_eq!(GraphSnapshot::from_graph_document(document).unwrap(), graph);
}

fn rendered_as_running(node: &GraphSnapshotNode) -> GraphNodeOutput {
    GraphNodeOutput {
        components: GraphNodeComponentsOnTheWire {
            state: Some(NodeStateOnTheWire::Running),
            ..GraphNodeComponentsOnTheWire::default()
        },
        ..rendered_as_stored(node)
    }
}

fn a_render_of(graph: &GraphSnapshot) -> GraphResponse {
    GraphResponse {
        asset: None,
        display_name: None,
        project_id: None,
        clock: Default::default(),
        graphics_frames_in_flight: Default::default(),
        project_root: false,
        comps_that_do_not_read: Vec::new(),
        condition: None,
        nodes: graph.nodes.iter().map(rendered_as_running).collect(),
        links: graph
            .links
            .iter()
            .map(|link| LinkOutput {
                id: format!("{}->{}", link.source.node, link.target.node),
                state: LinkStateOutput::Wired,
                ..rendered_as_drawn(link)
            })
            .collect(),
        references: Vec::new(),
        machine: "rig".to_string(),
        groups: Vec::new(),
        studio: None,
        function_node_pool: None,
        function_node_pool_handing_messages_on: None,
    }
}

#[test]
fn graph_renders_each_fragment_as_a_container_inside_its_container_that_reads_back() {
    let flattening =
        flattened(a_camera_through_look_holding_soft_into_a_display()).expect("flattens");
    let mut render = a_render_of(&flattening.graph_the_runtime_runs);
    flattening.fragments_as_drawn.render_into(&mut render);

    let names: Vec<&str> = render.nodes.iter().map(|node| node.name.as_str()).collect();
    assert_eq!(names, ["camera", "look", "display"]);
    let look = &render.nodes[1];
    assert_eq!(look.kind, Some(GraphNodeKindOnTheWire::Fragment));
    assert_eq!(look.id, LOOK_UUID);
    assert_eq!(look.ports.inputs[0].name, "video");
    assert_eq!(look.ports.outputs[0].name, "video");
    assert_eq!(
        look.ports.inputs[0].value_read,
        Some(the_read_of_an_input_a_link_feeds()),
        "`camera.video` feeds `look.video`"
    );
    let look_holds = look.fragment.as_ref().expect("look holds its fragment");
    let names: Vec<&str> = look_holds
        .nodes
        .iter()
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(names, ["source", "soft", "out"]);
    let soft = &look_holds.nodes[1];
    assert_eq!(soft.kind, Some(GraphNodeKindOnTheWire::Fragment));
    let soft_holds = soft.fragment.as_ref().expect("soft holds its fragment");
    let names: Vec<&str> = soft_holds
        .nodes
        .iter()
        .map(|node| node.name.as_str())
        .collect();
    assert_eq!(names, ["source", "blur", "tint", "out"]);
    assert_eq!(
        soft.ports.inputs[0].value_read,
        Some(the_read_of_an_input_a_link_feeds()),
        "`look`'s `source` feeds `soft`: {soft:?}"
    );
    let out_value = soft_holds.nodes[3]
        .ports
        .inputs
        .iter()
        .find(|input| input.name == "value")
        .expect("the `GraphOutput` `out` renders its `value`");
    assert_eq!(
        out_value.value_read,
        Some(the_read_of_an_input_a_link_feeds()),
        "`tint` feeds the `GraphOutput` `out`"
    );
    assert_eq!(
        soft_holds.nodes[1].components.state,
        Some(NodeStateOnTheWire::Running)
    );
    let blur_into_tint = &soft_holds.links[1];
    assert_eq!(
        (
            blur_into_tint.source.node.as_str(),
            blur_into_tint.target.node.as_str()
        ),
        ("blur", "tint")
    );
    assert_eq!(blur_into_tint.state, LinkStateOutput::Wired);
    assert_eq!(
        serde_json::Value::Object(soft_holds.nodes[2].input_values.clone()),
        serde_json::json!({
            "reads_radius_of": {"node": "blur"},
            "label_shaped_like_a_reference": {"node": "blur"},
        })
    );
    let outer_links: Vec<(&str, &str)> = render
        .links
        .iter()
        .map(|link| (link.source.node.as_str(), link.target.node.as_str()))
        .collect();
    assert_eq!(outer_links, [("camera", "look"), ("look", "display")]);

    let read_back = GraphSnapshot::from_graph_document(serde_json::to_value(&render).unwrap())
        .expect("the render loads");
    let written =
        GraphSnapshot::from_graph_document(a_camera_through_look_holding_soft_into_a_display())
            .unwrap();
    assert_eq!(
        read_back
            .with_graph_fragments_flattened(
                &node_types_describing_a_tint_that_reads_a_radius_by_reference()
            )
            .unwrap()
            .graph_the_runtime_runs,
        written
            .with_graph_fragments_flattened(
                &node_types_describing_a_tint_that_reads_a_radius_by_reference()
            )
            .unwrap()
            .graph_the_runtime_runs
    );
}

fn ids_and_states_of(links: &[LinkOutput]) -> Vec<(&str, LinkStateOutput)> {
    links
        .iter()
        .map(|link| (link.id.as_str(), link.state))
        .collect()
}

#[test]
fn each_drawn_link_through_a_fragment_renders_the_running_link_it_stands_for() {
    let flattening =
        flattened(a_camera_through_look_holding_soft_into_a_display()).expect("flattens");
    let mut render = a_render_of(&flattening.graph_the_runtime_runs);
    flattening.fragments_as_drawn.render_into(&mut render);

    let camera_into_blur = ("camera->look/soft/blur", LinkStateOutput::Wired);
    let tint_into_display = ("look/soft/tint->display", LinkStateOutput::Wired);
    assert_eq!(
        ids_and_states_of(&render.links),
        [camera_into_blur, tint_into_display]
    );
    let look_holds = render.nodes[1].fragment.as_ref().expect("look holds");
    assert_eq!(
        ids_and_states_of(&look_holds.links),
        [camera_into_blur, tint_into_display]
    );
    let soft_holds = look_holds.nodes[1].fragment.as_ref().expect("soft holds");
    assert_eq!(
        ids_and_states_of(&soft_holds.links),
        [
            camera_into_blur,
            ("look/soft/blur->look/soft/tint", LinkStateOutput::Wired),
            tint_into_display,
        ]
    );
    let outer_ends: Vec<(&str, &str)> = render
        .links
        .iter()
        .map(|link| (link.source.node.as_str(), link.target.node.as_str()))
        .collect();
    assert_eq!(outer_ends, [("camera", "look"), ("look", "display")]);
}

#[test]
fn a_drawn_link_into_a_fragment_renders_pending_while_the_link_it_stands_for_is() {
    let flattening =
        flattened(a_camera_through_look_holding_soft_into_a_display()).expect("flattens");
    let mut render = a_render_of(&flattening.graph_the_runtime_runs);
    for link in &mut render.links {
        if link.id == "camera->look/soft/blur" {
            link.state = LinkStateOutput::Pending;
        }
    }
    flattening.fragments_as_drawn.render_into(&mut render);

    assert_eq!(
        ids_and_states_of(&render.links),
        [
            ("camera->look/soft/blur", LinkStateOutput::Pending),
            ("look/soft/tint->display", LinkStateOutput::Wired),
        ]
    );
}

#[test]
fn a_drawn_link_into_a_fragment_port_nothing_runs_behind_renders_with_its_ends_alone() {
    let flattening =
        flattened(a_camera_through_look_holding_soft_into_a_display()).expect("flattens");
    let mut render = a_render_of(&flattening.graph_the_runtime_runs);
    render
        .links
        .retain(|link| link.id != "camera->look/soft/blur");
    flattening.fragments_as_drawn.render_into(&mut render);

    let camera_into_look = &render.links[0];
    assert_eq!(camera_into_look.id, "");
    assert_eq!(camera_into_look.state, LinkStateOutput::Pending);
}

#[test]
fn two_fragments_of_one_name_on_one_level_are_refused_naming_it() {
    let mut graph = a_camera_through_look_holding_soft_into_a_display();
    let second_look = serde_json::json!({
        "name": "Look", "type": "looks.generators:look",
        "fragment": {"nodes": [], "links": []},
    });
    graph["nodes"].as_array_mut().unwrap().push(second_look);
    let refusal = flattened(graph).expect_err("refused");
    assert!(
        matches!(&refusal, Error::NodeNameTaken { cast, .. } if cast == "look"),
        "{refusal}"
    );
}

#[test]
fn a_node_inside_a_fragment_is_read_only_to_a_live_removal_or_rename() {
    let flattening =
        flattened(a_camera_through_look_holding_soft_into_a_display()).expect("flattens");
    let drawn = crate::core::graph::graph_snapshot::GraphOnlyNodesAsDrawn {
        fragments_as_drawn: flattening.fragments_as_drawn,
        ..Default::default()
    };
    let refusal = drawn
        .refuse_a_node_change_a_drawn_link_names(
            "look/soft/blur",
            crate::core::graph::graph_snapshot::NodeChangeADrawnLinkBlocks::Removal,
        )
        .expect_err("refused")
        .to_string();
    assert!(
        refusal.contains("it is part of fragment `look/soft`, which its graph generator built"),
        "{refusal}"
    );
}

#[test]
fn a_node_nothing_runs_for_and_its_fragment_render_the_value_on_each_input_as_a_pin() {
    let mut graph = a_camera_through_look_holding_soft_into_a_display();
    graph["nodes"][1]["input_values"] = serde_json::json!({"strength": 2, "video": 1});
    graph["nodes"][1]["fragment"]["nodes"][1]["fragment"]["nodes"][1]["input_values"]["amount"] =
        serde_json::json!(3);
    let flattening = flattened(graph).expect("flattens");
    let mut render = a_render_of(&flattening.graph_the_runtime_runs);
    render.nodes.retain(|node| node.id != BLUR_UUID);
    flattening.fragments_as_drawn.render_into(&mut render);

    let look = &render.nodes[1];
    assert_eq!(
        serde_json::Value::Object(look.input_values.clone()),
        serde_json::json!({"strength": 2, "video": 1})
    );
    let soft_holds = look.fragment.as_ref().expect("look holds").nodes[1]
        .fragment
        .as_ref()
        .expect("soft holds");
    let blur = &soft_holds.nodes[1];
    assert_eq!(blur.name, "blur");
    assert_eq!(
        serde_json::Value::Object(blur.input_values.clone()),
        serde_json::json!({"radius": 8, "amount": 3})
    );
}

/// A camera into `look`, whose `GraphInput` feeds both its `blur` and its `tint`: one drawn link
/// that stands for two running links.
fn a_camera_into_look_feeding_blur_and_tint() -> serde_json::Value {
    serde_json::json!({
        "nodes": [
            {"name": "camera", "type": "tatolab.camera:CameraSource"},
            {"id": LOOK_UUID, "name": "look", "type": "looks.generators:look",
             "fragment": {
                 "nodes": [
                     {"name": "source", "type": GRAPH_INPUT_NODE_TYPE,
                      "input_values": {"port": "video", "pin_type": {"type": "texture"}}},
                     {"id": BLUR_UUID, "name": "blur", "type": "looks.nodes:Blur"},
                     {"id": TINT_UUID, "name": "tint", "type": TINT_NODE_TYPE},
                 ],
                 "links": [
                     {"source": {"node": "source", "port": "value"},
                      "target": {"node": "blur", "port": "video"}},
                     {"source": {"node": "source", "port": "value"},
                      "target": {"node": "tint", "port": "video"}},
                 ],
             }},
        ],
        "links": [
            {"source": {"node": "camera", "port": "video"},
             "target": {"node": "look", "port": "video"}},
        ],
    })
}

#[test]
fn a_drawn_link_into_a_fragment_says_what_any_running_link_it_stands_for_converts_and_warns_of() {
    use streamlib_node_schema::pin_type::PinLinkWarning;
    use streamlib_runtime_client_contract::local_api_wire_contract::PinLinkWarningOnTheWire;
    let vector_read_as_a_color = PinLinkWarningOnTheWire::of(&PinLinkWarning::VectorReadAsAColor);
    let texture_output_states_no_format =
        PinLinkWarningOnTheWire::of(&PinLinkWarning::TextureOutputStatesNoFormat);
    let flattening = flattened(a_camera_into_look_feeding_blur_and_tint()).expect("flattens");
    let mut render = a_render_of(&flattening.graph_the_runtime_runs);
    assert_eq!(render.links.len(), 2, "{:?}", render.links);
    for link in &mut render.links {
        match link.id.as_str() {
            "camera->look/blur" => {
                link.marks.warnings = vec![vector_read_as_a_color.clone()];
            }
            "camera->look/tint" => {
                link.marks.free_conversion = true;
                link.marks.warnings = vec![
                    vector_read_as_a_color.clone(),
                    texture_output_states_no_format.clone(),
                ];
            }
            other => panic!("no running link {other} in this graph"),
        }
    }
    flattening.fragments_as_drawn.render_into(&mut render);

    let camera_into_look = &render.links[0];
    assert_eq!(
        (
            camera_into_look.source.node.as_str(),
            camera_into_look.target.node.as_str()
        ),
        ("camera", "look")
    );
    assert!(
        camera_into_look.marks.free_conversion,
        "{camera_into_look:?}"
    );
    assert_eq!(
        camera_into_look.marks.warnings,
        [vector_read_as_a_color, texture_output_states_no_format],
        "each warning of either running link, once: {camera_into_look:?}"
    );
}

/// Mental-revert: rendering a placed comp with only the Inputs its comp declares, as before,
/// lists no `project` input, so the project it places reads no value on it.
#[test]
fn a_placed_comp_renders_its_comp_setting_as_an_input_reading_the_asset_it_places() {
    let placed_asset = serde_json::json!({"asset": "0b8f6f2e-9a51-4d3c-8f0e-2f6b4c1d7a10"});
    let mut graph = a_camera_through_look_holding_soft_into_a_display();
    graph["nodes"][1]["type"] = serde_json::json!(COMP_NODE_TYPE);
    graph["nodes"][1]["input_values"] = serde_json::json!({"comp": placed_asset});
    let flattening = flattened(graph).expect("flattens");
    let mut render = a_render_of(&flattening.graph_the_runtime_runs);
    flattening.fragments_as_drawn.render_into(&mut render);

    let placed = &render.nodes[1];
    let input_names: Vec<&str> = placed
        .ports
        .inputs
        .iter()
        .map(|input| input.name.as_str())
        .collect();
    assert_eq!(input_names, ["comp", "video"]);
    let project = &placed.ports.inputs[0];
    assert_eq!(
        project.pin.as_ref().map(|pin| &pin.pin_type),
        Some(&crate::core::descriptors::PinType::Asset {
            media: vec![crate::core::descriptors::ProjectAssetMedia::Comp],
        })
    );
    assert_eq!(
        project
            .value_read
            .as_ref()
            .and_then(|read| read.value.clone()),
        Some(placed_asset.clone())
    );
    assert_eq!(
        placed.input_values["comp"], placed_asset,
        "the input values `graph` serves keep their keys"
    );
}

/// `look` as a placed comp whose own `GraphInput` declares its Input as `input_port`.
fn a_placed_look_whose_input_is_named(input_port: &str) -> serde_json::Value {
    let mut graph = a_camera_through_look_holding_soft_into_a_display();
    graph["nodes"][1]["type"] = serde_json::json!(COMP_NODE_TYPE);
    graph["nodes"][1]["input_values"] =
        serde_json::json!({"comp": {"asset": "0b8f6f2e-9a51-4d3c-8f0e-2f6b4c1d7a10"}});
    graph["nodes"][1]["fragment"]["nodes"][0]["input_values"]["port"] =
        serde_json::json!(input_port);
    graph["links"][0]["target"]["port"] = serde_json::json!(input_port);
    graph
}

/// Mental-revert: without the refusal the placed comp flattens, and a link into its Input
/// `comp` also marks its `comp` setting as fed by that link.
#[test]
fn a_placed_comp_whose_input_is_named_like_its_comp_setting_is_refused_naming_both() {
    for input_port in ["comp", "Comp"] {
        let refusal = flattened(a_placed_look_whose_input_is_named(input_port))
            .expect_err("an Input named like the placed comp's setting is refused")
            .to_string();
        for named in [
            "placed comp `look`".to_string(),
            format!("the Input `{input_port}`"),
            "Graph Input `source`".to_string(),
            "own setting `comp`".to_string(),
        ] {
            assert!(refusal.contains(&named), "{named} in {refusal}");
        }
    }
}

#[test]
fn a_generated_fragment_may_name_its_input_comp() {
    let mut graph = a_placed_look_whose_input_is_named("comp");
    graph["nodes"][1]["type"] = serde_json::json!("looks.generators:look");
    flattened(graph).expect("only a placed comp has a `comp` setting to collide with");
}

/// `look` around `soft`, whose blur reads its radius from the Input `strength` each declares,
/// `look` holding `values`.
fn a_look_whose_strength_reaches_the_blur_inside_it(values: serde_json::Value) -> GraphSnapshot {
    let strength = serde_json::json!({
        "name": "strength", "type": GRAPH_INPUT_NODE_TYPE,
        "input_values": {"port": "strength", "pin_type": {"type": "integer"}},
    });
    GraphSnapshot::from_graph_document(serde_json::json!({
        "nodes": [
            {"name": "amount", "type": "looks.nodes:Amount"},
            {"id": LOOK_UUID, "name": "look", "type": COMP_NODE_TYPE, "input_values": values,
             "fragment": {
                 "nodes": [
                     strength,
                     {"id": SOFT_UUID, "name": "soft", "type": COMP_NODE_TYPE,
                      "fragment": {
                          "nodes": [
                              strength,
                              {"id": BLUR_UUID, "name": "blur", "type": "looks.nodes:Blur",
                               "input_values": {"radius": 8, "size": 3}},
                          ],
                          "links": [
                              {"source": {"node": "strength", "port": "value"},
                               "target": {"node": "blur", "port": "radius"}},
                              {"source": {"node": "strength", "port": "value"},
                               "target": {"node": "blur", "port": "edge", "member": "width"}},
                          ],
                      }},
                 ],
                 "links": [
                     {"source": {"node": "strength", "port": "value"},
                      "target": {"node": "soft", "port": "strength"}},
                 ],
             }},
        ],
    }))
    .unwrap()
}

fn the_values_the_blur_runs_with(graph: &GraphSnapshot) -> serde_json::Value {
    graph
        .with_graph_fragments_flattened(&NodeTypesOneProjectResolves::new())
        .expect("flattens")
        .graph_the_runtime_runs
        .nodes
        .iter()
        .find(|node| node.name == "look/soft/blur")
        .map(|blur| serde_json::Value::Object(blur.input_values.clone()))
        .expect("the blur runs")
}

#[test]
fn a_value_set_on_a_placed_comps_input_reaches_what_it_feeds_through_each_comp_it_is_placed_in() {
    let set = a_look_whose_strength_reaches_the_blur_inside_it(serde_json::json!({"strength": 21}));
    assert_eq!(
        the_values_the_blur_runs_with(&set),
        serde_json::json!({"radius": 21, "size": 3, "edge": {"width": 21}})
    );
    for none_set in [serde_json::json!({}), serde_json::json!({"strength": null})] {
        assert_eq!(
            the_values_the_blur_runs_with(&a_look_whose_strength_reaches_the_blur_inside_it(
                none_set
            )),
            serde_json::json!({"radius": 8, "size": 3}),
            "the node inside keeps its own"
        );
    }
}

#[test]
fn a_link_into_a_placed_comps_input_feeds_what_the_value_set_on_it_does() {
    let mut linked =
        a_look_whose_strength_reaches_the_blur_inside_it(serde_json::json!({"strength": 21}));
    linked.links = vec![link_named(("amount", "value"), ("look", "strength"))];
    let flattening = linked
        .with_graph_fragments_flattened(&NodeTypesOneProjectResolves::new())
        .expect("flattens");
    let into_the_blur: Vec<&str> = flattening
        .graph_the_runtime_runs
        .links
        .iter()
        .filter(|link| link.source.node == "amount" && link.target.node == "look/soft/blur")
        .map(|link| link.target.port.as_str())
        .collect();
    assert_eq!(into_the_blur, ["radius", "edge"]);
    assert_eq!(the_values_the_blur_runs_with(&linked)["radius"], 21);
}

#[test]
fn a_value_a_placed_comps_input_does_not_take_reaches_nothing_inside_it() {
    assert_eq!(
        the_values_the_blur_runs_with(&a_look_whose_strength_reaches_the_blur_inside_it(
            serde_json::json!({"strength": true})
        )),
        serde_json::json!({"radius": 8, "size": 3}),
        "`strength` is an integer"
    );
}

/// The `reads_radius_of` the tint inside `look` runs with, stored as `blur` and fed by the Input
/// `reads`, which holds `value` and declares no pin type of its own.
fn what_a_tint_reads_the_radius_of_while_its_comp_holds(value: serde_json::Value) -> String {
    let graph = GraphSnapshot::from_graph_document(serde_json::json!({
        "nodes": [{
            "id": LOOK_UUID, "name": "look", "type": COMP_NODE_TYPE,
            "input_values": {"reads": value},
            "fragment": {
                "nodes": [
                    {"name": "reads", "type": GRAPH_INPUT_NODE_TYPE,
                     "input_values": {"port": "reads"}},
                    {"id": TINT_UUID, "name": "tint", "type": TINT_NODE_TYPE,
                     "input_values": {"reads_radius_of": {"node": "blur"}}},
                ],
                "links": [
                    {"source": {"node": "reads", "port": "value"},
                     "target": {"node": "tint", "port": "reads_radius_of"}},
                ],
            },
        }],
    }))
    .unwrap();
    graph
        .with_graph_fragments_flattened(
            &node_types_describing_a_tint_that_reads_a_radius_by_reference(),
        )
        .expect("flattens")
        .graph_the_runtime_runs
        .nodes[0]
        .input_values["reads_radius_of"]["node"]
        .as_str()
        .expect("it names a node")
        .to_owned()
}

#[test]
fn a_node_inside_a_placed_comp_keeps_its_own_value_over_one_its_input_does_not_take() {
    assert_eq!(
        what_a_tint_reads_the_radius_of_while_its_comp_holds(serde_json::json!({"node": "glow"})),
        "glow"
    );
    assert_eq!(
        what_a_tint_reads_the_radius_of_while_its_comp_holds(true.into()),
        "blur"
    );
}
