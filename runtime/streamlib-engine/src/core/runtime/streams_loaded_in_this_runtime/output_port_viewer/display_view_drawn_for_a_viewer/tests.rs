// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;

use serde_json::Value;
use streamlib_runtime_client_contract::local_api_wire_contract::DisplayInAnOcio;

use super::*;
use crate::core::graph::display_view_of_a_viewer::is_a_node_type_the_runtime_runs_for_itself;
use crate::core::compiler::compiler_ops::function_node_island::tests::{
    a_graph_resolving_these_function_node_types, add_a_node, link,
};
use crate::core::descriptors::{NodeClassShortName, NodeDescriptor, PinDeclaration, PortDescriptor};
use crate::core::graph::{Graph, OutputLinkPortRef};
use crate::core::runtime::streams_loaded_in_this_runtime::live_graph_reconciled_to_a_graph_document::{
    the_live_links_as_given_by_node_uuid_of, the_live_nodes_as_given_of,
};
use crate::core::runtime::streams_loaded_in_this_runtime::stream_step_coordinator::StepLedgerReading;
use crate::core::test_support::{MockNode, MockOutputOnlyNode};

fn a_texture() -> PinType {
    PinType::Texture {
        pixel_formats: Vec::new(),
    }
}

/// A graph whose `camera` feeds a reader the stream draws and a viewer's display view: the
/// graph, the camera, the reader and the display view.
fn a_camera_read_by_a_node_and_a_viewers_display_view() -> (Graph, NodeRunId, NodeRunId, NodeRunId)
{
    let display_view_type = NodeClassImportPath::new(DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE).unwrap();
    let mut graph = a_graph_resolving_these_function_node_types([]);
    graph
        .node_types_this_stream_resolves()
        .register_a_described_type_that_runs_no_node_for_a_test(
            NodeDescriptor::new(
                NodeClassShortName::new("DisplayViewOfAViewer").unwrap(),
                display_view_type,
                "a viewer's display view, for a test",
            )
            .with_input(PortDescriptor::new(
                DISPLAY_VIEW_OF_A_VIEWER_PICTURE_INPUT,
                "",
                true,
                PinDeclaration::exactly(a_texture()),
            ))
            .with_output(PortDescriptor::new(
                DISPLAY_VIEW_OF_A_VIEWER_DISPLAYED_OUTPUT,
                "",
                false,
                PinDeclaration::exactly(a_texture()),
            )),
            None,
        )
        .unwrap();
    let camera = add_a_node(
        &mut graph,
        MockOutputOnlyNode::node_class_import_path().as_str(),
        Value::Null,
    );
    let reader = add_a_node(
        &mut graph,
        MockNode::node_class_import_path().as_str(),
        Value::Null,
    );
    let display_view = add_a_node(
        &mut graph,
        DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE,
        serde_json::json!({"display": "sRGB - Display", "view": "Un-tone-mapped"}),
    );
    link(&mut graph, (&camera, "out1"), (&reader, "in1"));
    link(
        &mut graph,
        (&camera, "out1"),
        (&display_view, DISPLAY_VIEW_OF_A_VIEWER_PICTURE_INPUT),
    );
    (graph, camera, reader, display_view)
}

#[test]
fn graph_lists_neither_a_viewers_display_view_nor_its_link() {
    let (graph, ..) = a_camera_read_by_a_node_and_a_viewers_display_view();

    let rendered = graph.to_graph_response("rig".to_string());

    let mut node_types: Vec<&str> = rendered
        .nodes
        .iter()
        .map(|node| node.node_type.as_str())
        .collect();
    node_types.sort_unstable();
    let mut expected = vec![
        MockNode::node_class_import_path().as_str().to_owned(),
        MockOutputOnlyNode::node_class_import_path()
            .as_str()
            .to_owned(),
    ];
    expected.sort_unstable();
    assert_eq!(node_types, expected, "the stream's own nodes alone");
    assert_eq!(rendered.links.len(), 1, "{:?}", rendered.links);
    assert_eq!(rendered.links[0].target.port, "in1");
}

#[test]
fn a_reconcile_to_the_document_holds_no_viewers_display_view_or_its_link() {
    let (graph, camera, reader, _) = a_camera_read_by_a_node_and_a_viewers_display_view();
    let uuid_of =
        |node_run_id: &NodeRunId| graph.traversal().v(node_run_id).first().unwrap().node_uuid;

    let live_nodes = the_live_nodes_as_given_of(&graph);
    let live_links = the_live_links_as_given_by_node_uuid_of(&graph);

    let mut live_node_uuids: Vec<Uuid> = live_nodes.iter().map(|node| node.node_uuid).collect();
    live_node_uuids.sort_unstable();
    let mut expected = vec![uuid_of(&camera), uuid_of(&reader)];
    expected.sort_unstable();
    assert_eq!(live_node_uuids, expected);
    assert_eq!(live_links.len(), 1);
    assert_eq!(live_links[0].link_as_given.target_node, uuid_of(&reader));
}

#[test]
fn no_catalog_offers_a_viewers_display_view() {
    let display_view_type = NodeClassImportPath::new(DISPLAY_VIEW_OF_A_VIEWER_NODE_TYPE).unwrap();
    assert!(is_a_node_type_the_runtime_runs_for_itself(
        &display_view_type
    ));
    assert!(!is_a_node_type_the_runtime_runs_for_itself(
        &MockNode::node_class_import_path()
    ));
}

/// The viewer's read of a port, as [`the_port_a_viewer_reads`] finds it, carrying `pin_type`.
fn a_port_carrying(pin_type: Option<PinType>) -> ThePortAViewerReads {
    ThePortAViewerReads {
        source: OutputLinkPortRef::new(NodeRunId::from("camera-run"), "out1"),
        node_name: "camera".to_string(),
        pin_type,
    }
}

#[test]
fn a_display_view_is_refused_for_a_port_carrying_no_texture_naming_what_it_carries() {
    let refused = |pin_type| {
        refuse_a_display_view_of_a_port_carrying_no_texture(
            "main",
            ("1c1c", "out1"),
            &a_port_carrying(pin_type),
        )
    };

    assert!(refused(Some(a_texture())).is_ok());
    let words = refused(Some(PinType::Audio {})).unwrap_err().to_string();
    assert!(words.contains("it carries a "), "{words}");
    assert!(words.contains("a display view draws a Texture"), "{words}");
    let words = refused(None).unwrap_err().to_string();
    assert!(words.contains("it carries no pin type"), "{words}");
}

fn the_studio_config_listed() -> ListColourSpacesToolResult {
    ListColourSpacesToolResult {
        ocio: "ocio://studio-config".to_string(),
        default_display: "sRGB - Display".to_string(),
        default_view: "ACES 2.0 - SDR 100 nits (Rec.709)".to_string(),
        colour_spaces: Vec::new(),
        displays: vec![DisplayInAnOcio {
            name: "sRGB - Display".to_string(),
            views: vec![
                "ACES 2.0 - SDR 100 nits (Rec.709)".to_string(),
                "Un-tone-mapped".to_string(),
            ],
            colour_space_of_each_view: BTreeMap::from([
                (
                    "ACES 2.0 - SDR 100 nits (Rec.709)".to_string(),
                    "sRGB - Display".to_string(),
                ),
                ("Un-tone-mapped".to_string(), "sRGB - Display".to_string()),
            ]),
        }],
        looks: Vec::new(),
    }
}

#[test]
fn a_listed_view_names_the_colour_space_it_writes() {
    assert_eq!(
        the_colour_space_a_listed_view_writes(
            &the_studio_config_listed(),
            &DisplayViewAViewerAsksFor {
                display: "sRGB - Display".to_string(),
                view: "ACES 2.0 - SDR 100 nits (Rec.709)".to_string()
            },
        )
        .unwrap(),
        "sRGB - Display"
    );
}

#[test]
fn a_display_or_view_the_config_does_not_hold_is_refused_naming_those_it_does() {
    let listed = the_studio_config_listed();

    let words = the_colour_space_a_listed_view_writes(
        &listed,
        &DisplayViewAViewerAsksFor {
            display: "P3 - Display".to_string(),
            view: "Raw".to_string(),
        },
    )
    .unwrap_err()
    .to_string();
    assert!(
        words.contains("has no display \"P3 - Display\"; it has \"sRGB - Display\""),
        "{words}"
    );

    let words = the_colour_space_a_listed_view_writes(
        &listed,
        &DisplayViewAViewerAsksFor {
            display: "sRGB - Display".to_string(),
            view: "Filmic".to_string(),
        },
    )
    .unwrap_err()
    .to_string();
    assert!(
        words.contains(
            "has no view \"Filmic\"; it has \"ACES 2.0 - SDR 100 nits (Rec.709)\", \"Un-tone-mapped\""
        ),
        "{words}"
    );
}

#[test]
fn no_step_of_a_stepped_stream_waits_on_a_viewers_display_view_or_its_link() {
    let (graph, camera, reader, display_view) =
        a_camera_read_by_a_node_and_a_viewers_display_view();
    let link_into_the_display_view = graph
        .traversal()
        .e(())
        .iter()
        .find(|link| link.to_port().node_run_id() == &display_view)
        .map(|link| link.id.to_string())
        .unwrap();

    let reading = StepLedgerReading::read_off(&graph);

    let mut nodes_read: Vec<&String> = reading.nodes_by_node_run_id.keys().collect();
    nodes_read.sort_unstable();
    let mut expected = [camera.to_string(), reader.to_string()];
    expected.sort_unstable();
    assert_eq!(nodes_read, expected.iter().collect::<Vec<_>>());
    assert!(
        reading
            .link_ids_off_the_balance
            .contains(&link_into_the_display_view)
    );
    assert!(
        !reading
            .links_by_link_id
            .contains_key(&link_into_the_display_view)
    );
}
