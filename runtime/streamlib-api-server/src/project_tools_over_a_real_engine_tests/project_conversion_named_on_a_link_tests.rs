// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A conversion a project's own Python node states is named, never placed: a link only it
//! bridges is refused with `link_needs_a_module_conversion` and the `transact` that places it,
//! and `check_link` answers the same. The node types are the `every-pin-kind` sample's, as its
//! interpreter describes them: `SweepAt` gives the sample's named type `Sweep`, `SweepPosition`
//! states `conversion=True` from a `Sweep` to a Float, and `Warmth` takes a Float on `base`.

use super::*;

const SWEEP_AT_TYPE: &str = "nodes.sweep:SweepAt";
const SWEEP_POSITION_TYPE: &str = "nodes.sweep:SweepPosition";
const WARMTH_TYPE: &str = "nodes.beat:Warmth";

fn a_sweep() -> PinType {
    serde_json::from_value(json!({ "type": "named", "named_pin_type": "nodes.sweep:Sweep" }))
        .expect("the sample's named type")
}

fn a_float() -> PinType {
    PinType::Float { exact_size: None }
}

/// A loaded comp `main` of a project, holding a `sweep` of `SweepAt` and a `warmth` of
/// `Warmth`, its project resolving the sample's three node types as its interpreter described
/// them, none declared by an installed module; its id, the project and the two nodes' UUIDs.
async fn a_project_holding_a_sweep_and_a_warmth(
    engine: &AnEngineRecordingItsProjectsInATemporaryStateDirectory,
) -> (String, ProjectWithGraphDocuments, String, String) {
    let project = ProjectWithGraphDocuments::holding(json!({
        "comp": "main", "nodes": [], "links": [],
    }));
    let project_id = engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let loaded = engine
        .engine
        .loaded_project_of_the_id(&project_id)
        .expect("the project is loaded");
    let node_types = loaded.node_types_this_project_resolves();
    for descriptor in [
        a_python_function_node_type(
            SWEEP_AT_TYPE,
            vec![
                a_typed_port("position", a_float()),
                a_typed_port("width", a_float()),
            ],
            vec![a_typed_port("result", a_sweep())],
        ),
        a_python_function_node_type(
            SWEEP_POSITION_TYPE,
            vec![a_typed_port("sweep", a_sweep())],
            vec![a_typed_port("result", a_float())],
        )
        .stating_a_conversion(),
        a_python_function_node_type(
            WARMTH_TYPE,
            vec![a_typed_port("base", a_float())],
            vec![a_typed_port("result", a_float())],
        ),
    ] {
        node_types
            .register_a_described_type_that_runs_no_node_for_a_test(descriptor, None)
            .expect("the project resolves the sample's node type");
    }
    let comp = project.comp_asset_of("main");
    let added = engine
        .the_answer_or_the_refusal_of(
            "transact",
            json!({
                "author": an_agent_named("alice"),
                "operations": [
                    { "operation": "add_node", "comp": comp, "type": SWEEP_AT_TYPE,
                      "name": "sweep" },
                    { "operation": "add_node", "comp": comp, "type": WARMTH_TYPE,
                      "name": "warmth" },
                ],
            }),
        )
        .await
        .unwrap_or_else(|refusal| panic!("the two nodes are placed: {refusal:?}"));
    let the_uuid_of = |index: usize| {
        added["added_nodes"][index]["node"]
            .as_str()
            .expect("an added node's UUID")
            .to_owned()
    };
    let (sweep, warmth) = (the_uuid_of(0), the_uuid_of(1));
    (project_id, project, sweep, warmth)
}

/// A link from a `Sweep` into a Float is refused with `link_needs_a_module_conversion`, naming
/// the project's `SweepPosition`, and its `suggested_call` is the `transact` placing it between
/// the two ends; `check_link` answers that same refusal and call, and nothing is placed.
///
/// Mental-revert: refusing a conversion no installed module declares refuses `SweepPosition` as
/// the project registers it, and the project has no conversion to name.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_only_a_projects_conversion_bridges_is_refused_naming_it_with_the_call_placing_it() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let (_, project, sweep, warmth) = a_project_holding_a_sweep_and_a_warmth(&engine).await;

    engine
        .the_call_placing_the_conversion_a_refused_link_names(
            &project.comp_asset_of("main").to_string(),
            &json!({
                "comp": project.comp_asset_of("main"),
                "source": { "node": sweep, "port": "result" },
                "target": { "node": warmth, "port": "base" },
            }),
            ConversionToPlace {
                node_type: SWEEP_POSITION_TYPE,
                input_port: "sweep",
                output_port: "result",
            },
        )
        .await;

    assert_eq!(
        project.the_graph_document_of("main")["nodes"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "neither the refused connect nor the check placed a node"
    );
}

/// `list_pin_types` lists the conversion a project's node type states beside the built-in ones,
/// read from the conversions the project's loaded comp resolves.
///
/// Mental-revert: listing the native conversions alone leaves `SweepPosition` out of the named
/// type's row.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversion_a_projects_loaded_project_resolves_is_listed_among_the_pin_types() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let (_, project, _, _) = a_project_holding_a_sweep_and_a_warmth(&engine).await;

    let listed = engine
        .the_answer_or_the_refusal_of(
            "list_pin_types",
            json!({ "project_directory": project.path() }),
        )
        .await
        .unwrap_or_else(|refusal| panic!("the pin types are listed: {refusal:?}"));

    let converts_to: Vec<Value> = listed["pin_types"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|row| row["converts_to"].as_array().cloned().unwrap_or_default())
        .collect();
    assert!(
        converts_to
            .iter()
            .any(|conversion| conversion["node_type"] == SWEEP_POSITION_TYPE),
        "{listed}"
    );
}

const FACE_TYPE: &str = "nodes.scene:Face";
const FACE_POINTS_TO_3D_TYPE: &str = "nodes.scene:FacePointsTo3D";
const COPIES_TYPE: &str = "nodes.scene:Copies";
const MATERIAL_TYPE: &str = "nodes.scene:Material";

fn a_port_meaning(name: &str, pin_type: PinType, meaning: &str) -> PortDescriptor {
    let mut port = a_typed_port(name, pin_type);
    port.pin_declaration
        .as_mut()
        .expect("a typed port")
        .annotations
        .meaning = Some(meaning.to_owned());
    port
}

/// A link whose two ends carry one type and state meanings a node type of the project states it
/// converts between is refused in those meanings, naming that node type, and so is a picture
/// into a pin that needs what a node type makes of a picture its pin group takes. The call each
/// refusal suggests places the node and links it through the pins it names.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_refused_by_what_its_ends_mean_names_the_node_whose_pins_convert_it() {
    let engine = AnEngineRecordingItsProjectsInATemporaryStateDirectory::new();
    let project = ProjectWithGraphDocuments::holding(json!({
        "comp": "main", "nodes": [], "links": [],
    }));
    let project_id = engine.a_comp_loaded_from_its_graph_document(&project, "main");
    let tensor = || PinType::Tensor {};
    let picture = || PinType::Texture {
        pixel_formats: Vec::new(),
    };
    let mut material = a_python_function_node_type(
        MATERIAL_TYPE,
        Vec::new(),
        vec![a_port_meaning("material", a_sweep(), "a material")],
    )
    .converting_between("inputs.picture", "material");
    material.pin_groups = vec![PinGroupDescriptor {
        name: "inputs".to_owned(),
        description: String::new(),
        inputs: vec![a_typed_port("picture", picture())],
        outputs: Vec::new(),
    }];
    let loaded = engine
        .engine
        .loaded_project_of_the_id(&project_id)
        .expect("the project is loaded");
    let node_types = loaded.node_types_this_project_resolves();
    for descriptor in [
        a_python_function_node_type(
            FACE_TYPE,
            Vec::new(),
            vec![
                a_port_meaning("points", tensor(), "places in the picture"),
                a_typed_port("picture", picture()),
            ],
        ),
        a_python_function_node_type(
            FACE_POINTS_TO_3D_TYPE,
            vec![
                a_port_meaning("face_points", tensor(), "places in the picture"),
                a_typed_port("head", tensor()),
            ],
            vec![a_port_meaning("positions", tensor(), "places in the scene")],
        )
        .converting_between("face_points", "positions"),
        a_python_function_node_type(
            COPIES_TYPE,
            vec![
                a_port_meaning("positions", tensor(), "places in the scene"),
                a_port_meaning("material", a_sweep(), "a material"),
            ],
            Vec::new(),
        ),
        material,
    ] {
        node_types
            .register_a_described_type_that_runs_no_node_for_a_test(descriptor, None)
            .expect("the project resolves the node type");
    }
    let comp = project.comp_asset_of("main");
    let added = engine
        .the_answer_or_the_refusal_of(
            "transact",
            json!({
                "author": an_agent_named("alice"),
                "operations": [
                    { "operation": "add_node", "comp": comp, "type": FACE_TYPE, "name": "Face" },
                    { "operation": "add_node", "comp": comp, "type": COPIES_TYPE,
                      "name": "Copies" },
                ],
            }),
        )
        .await
        .unwrap_or_else(|refusal| panic!("the two nodes are placed: {refusal:?}"));
    let (face, copies) = (
        &added["added_nodes"][0]["node"],
        &added["added_nodes"][1]["node"],
    );

    for (output, input, conversion, said) in [
        (
            "points",
            "positions",
            ConversionToPlace {
                node_type: FACE_POINTS_TO_3D_TYPE,
                input_port: "face_points",
                output_port: "positions",
            },
            "`Face.points` gives places in the picture. `Copies.positions` needs places in the \
             scene. To fix: place a FacePointsTo3D node",
        ),
        (
            "picture",
            "material",
            ConversionToPlace {
                node_type: MATERIAL_TYPE,
                input_port: "inputs.0.picture",
                output_port: "material",
            },
            "`Face.picture` gives a Texture. `Copies.material` needs a material. To fix: place a \
             Material node",
        ),
    ] {
        let link = json!({
            "comp": comp,
            "source": { "node": face, "port": output },
            "target": { "node": copies, "port": input },
        });
        let mut refused = link.clone();
        refused["author"] = an_agent_named("alice");
        let refusal = engine
            .the_answer_or_the_refusal_of("connect", refused)
            .await
            .expect_err("the two ends do not mean one thing");
        assert!(refusal.runtime_words.contains(said), "{refusal:?}");
        let mut placing = engine
            .the_call_placing_the_conversion_a_refused_link_names(
                &comp.to_string(),
                &link,
                conversion,
            )
            .await;
        placing["author"] = an_agent_named("alice");
        let placed = engine
            .the_answer_or_the_refusal_of("transact", placing)
            .await
            .unwrap_or_else(|refusal| panic!("the suggested call is taken: {refusal:?}"));
        assert_eq!(
            placed["connected_links"].as_array().map(Vec::len),
            Some(2),
            "{placed}"
        );
    }
}
