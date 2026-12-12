// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node's name is cast to lowercase URL-safe, a defaulted duplicate takes
//! the next free `-2`, and a typed duplicate is refused — and the name the add
//! reports is the one `graph` renders.
//!
//! The unit coverage of the rule lives beside `add_v`; what this locks is the
//! path an author meets: the add reports the assigned name a handle carries,
//! and the graph JSON — the payload `tatolab graph` and the `graph` operation
//! serve — carries the assigned names, not the requested ones.

use serial_test::serial;
use streamlib::sdk::descriptors::{
    NodeClassImportPath, NodeClassShortName, NodeDescriptor, PortDescriptor,
};
use streamlib::sdk::descriptors::{PinDeclaration, PinType};
use streamlib::sdk::error::Error;
use streamlib::sdk::nodes::{NODE_REGISTRY, NodeSpec};
use streamlib::sdk::runtime::Runner;
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

/// An empty project loaded into `runner`, its project in `project_directory`.
fn an_empty_project_loaded_into(
    runner: &Runner,
    project_directory: &std::path::Path,
) -> std::sync::Arc<streamlib::sdk::runtime::LoadedProjectInThisRuntime> {
    runner
        .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
            project_directory,
            "main",
        ))
        .expect("an empty project loads")
}

fn register_test_type(short: &str) -> NodeClassImportPath {
    register_test_type_named(short, short)
}

/// Register under an import path whose trailing segment is `path_tail` while
/// the descriptor's short name is `short_name`.
fn register_test_type_named(path_tail: &str, short_name: &str) -> NodeClassImportPath {
    let import_path = NodeClassImportPath::new(format!("{}::{path_tail}", module_path!())).unwrap();
    let descriptor = NodeDescriptor::new(
        NodeClassShortName::new(short_name).unwrap(),
        import_path.clone(),
        "node name test",
    )
    .with_input(PortDescriptor::new(
        "_unused_in",
        "",
        false,
        PinDeclaration::exactly(PinType::Texture {
            pixel_formats: Vec::new(),
        }),
    ))
    .with_output(PortDescriptor::new(
        "_unused_out",
        "",
        false,
        PinDeclaration::exactly(PinType::Texture {
            pixel_formats: Vec::new(),
        }),
    ));
    let _ = NODE_REGISTRY.register_descriptor_only(descriptor);
    import_path
}

/// Every node's name, in node-iteration order, as the graph JSON renders it.
fn node_names_in_the_graph_json(
    project: &streamlib::sdk::runtime::LoadedProjectInThisRuntime,
) -> Vec<String> {
    project.to_json().expect("graph json")["nodes"]
        .as_array()
        .expect("nodes array")
        .iter()
        .map(|node| {
            node["name"]
                .as_str()
                .expect("every node renders a name")
                .to_string()
        })
        .collect()
}

#[test]
#[serial]
fn the_graph_json_carries_distinct_names_for_two_defaulted_nodes_of_one_type() {
    let camera = register_test_type("SuffixedCamera");

    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().unwrap();

    let project = an_empty_project_loaded_into(&runner, project_directory.path());
    project
        .add_node(NodeSpec::new(camera.clone(), serde_json::json!({})))
        .unwrap();
    project
        .add_node(NodeSpec::new(camera, serde_json::json!({})))
        .unwrap();

    assert_eq!(
        node_names_in_the_graph_json(&project),
        vec!["suffixedcamera", "suffixedcamera-2"],
        "`tatolab graph` must name the two instances apart"
    );
}

#[test]
#[serial]
fn the_read_back_name_is_the_cast_of_the_typed_one() {
    let camera = register_test_type("ReadBackCamera");

    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().unwrap();

    let project = an_empty_project_loaded_into(&runner, project_directory.path());
    let name = project
        .add_node_reporting_its_name(
            NodeSpec::new(camera, serde_json::json!({})).with_display_name("Front Camera"),
        )
        .unwrap()
        .name;

    assert_eq!(name, "front-camera");
    assert_eq!(node_names_in_the_graph_json(&project), vec!["front-camera"]);
}

#[test]
#[serial]
fn a_typed_duplicate_is_refused_by_name_and_adds_nothing() {
    let camera = register_test_type("TypedTwiceCamera");

    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().unwrap();

    let project = an_empty_project_loaded_into(&runner, project_directory.path());
    project
        .add_node(
            NodeSpec::new(camera.clone(), serde_json::json!({})).with_display_name("FrontCam"),
        )
        .unwrap();
    let refusal = project
        .add_node(NodeSpec::new(camera, serde_json::json!({})).with_display_name("frontcam"));

    match refusal {
        Err(Error::NodeNameTaken { name, cast }) => {
            assert_eq!(name, "frontcam");
            assert_eq!(cast, "frontcam");
        }
        other => panic!("expected NodeNameTaken, got {other:?}"),
    }
    assert_eq!(node_names_in_the_graph_json(&project), vec!["frontcam"]);
}

/// The suffix reaches the name and nothing else: identity is never derived
/// from the name, so the two nodes stay one type.
#[test]
#[serial]
fn the_suffix_never_reaches_the_node_type() {
    let camera = register_test_type("TypeUntouchedCamera");

    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().unwrap();

    let project = an_empty_project_loaded_into(&runner, project_directory.path());
    project
        .add_node(NodeSpec::new(camera.clone(), serde_json::json!({})))
        .unwrap();
    project
        .add_node(NodeSpec::new(camera.clone(), serde_json::json!({})))
        .unwrap();

    let graph = project.to_json().expect("graph json");
    for node in graph["nodes"].as_array().expect("nodes array") {
        assert_eq!(node["type"], serde_json::json!(camera.as_str()));
    }
}

/// The default name is read off the registered descriptor, never recovered
/// from the import path.
///
/// The two are deliberately different here: the path ends `WidgetronImpl`, the
/// descriptor says `Widgetron`. Any implementation that splits the path on `::`
/// — the grammar re-invention #1840 forbids — yields `WidgetronImpl` and fails.
/// A fixture where the two coincided would pass under either mechanism and
/// prove nothing.
#[test]
#[serial]
fn the_default_name_comes_from_the_descriptor_not_the_import_path() {
    let widgetron = register_test_type_named("WidgetronImpl", "Widgetron");

    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().unwrap();

    let project = an_empty_project_loaded_into(&runner, project_directory.path());
    project
        .add_node(NodeSpec::new(widgetron.clone(), serde_json::json!({})))
        .expect("the fixture type is registered");

    assert_eq!(
        node_names_in_the_graph_json(&project),
        vec!["widgetron".to_string()],
        "the name must be the descriptor's short name cast, not the path's tail"
    );
    assert!(
        widgetron.as_str().ends_with("::WidgetronImpl"),
        "the fixture only proves anything while the two genuinely differ"
    );
}
