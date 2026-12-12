// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::descriptors::{PinDeclaration, PinType};
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

#[test]
#[serial]
fn a_replace_whose_node_code_does_not_describe_a_type_holds_the_comp_failed_from_its_document() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(
        the_graph_of_a_comp_naming_a_type_not_described("camera"),
    );
    let camera = project.project_id_of("camera");
    let previous_record = a_record_of(&project, "camera");
    let previous = a_recorded_project_loaded_without_its_start(
        &runner,
        state_directory.path(),
        &previous_record,
    );

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .expect("a type not described is a failed project, not a refused run");

    let (loaded_project, failed_because) = the_one_failed_project_of(&run);
    assert!(
        failed_because.contains("AbsentNodeType")
            && failed_because.contains("its node `camera/absent`"),
        "the failure names the node by its comp and its own name there: {failed_because}"
    );
    assert_eq!(loaded_project.project_id, camera);
    assert!(loaded_project.replaced_a_recorded_comp);
    assert!(
        previous.has_ended(),
        "the replace unloaded the previous comp"
    );
    let held = runner.loaded_project_of_the_id(&camera).unwrap();
    assert!(held.is_held_from_its_document() && held.runtime_context.lock().is_none());
    assert_eq!(held.node_count(), 2, "every node of its document is held");
    assert!(
        held.node_types_this_project_resolves()
            .placeholder_of_the_node_type_not_described(
                &NodeClassImportPath::new("tatolab.absent:AbsentNodeType").unwrap()
            )
            .is_some()
    );
    assert_eq!(
        the_record_of(state_directory.path(), &camera)
            .failed_because
            .as_deref(),
        Some(failed_because)
    );
    let listed = runner
        .list_open_projects()
        .into_iter()
        .find(|listed| listed.project_id == camera)
        .unwrap();
    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert!(
        listed
            .failed_because
            .as_deref()
            .is_some_and(|why| why.contains("absent`")),
        "{listed:?}"
    );
}

#[test]
#[serial]
fn a_link_between_two_nodes_of_types_not_described_is_held_with_its_exposed_field() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let mut graph = the_graph_of_a_comp_naming_a_type_not_described("camera");
    let mut second_absent = graph["nodes"][1].clone();
    second_absent["name"] = serde_json::json!("second_absent");
    second_absent["type"] = serde_json::json!("tatolab.absent:SecondAbsentNodeType");
    second_absent["exposed_config_fields"] = serde_json::json!(["strength"]);
    graph["nodes"].as_array_mut().unwrap().push(second_absent);
    graph["links"] = serde_json::json!([
        {
            "source": { "node": "source", "port": "out1" },
            "target": { "node": "absent", "port": "video" },
        },
        {
            "source": { "node": "absent", "port": "result" },
            "target": { "node": "second_absent", "port": "video" },
        },
    ]);
    let project = ProjectWithGraphDocuments::holding(graph);
    let camera = project.project_id_of("camera");

    a_project_opened_on(&runner, &project);

    let held = runner.loaded_project_of_the_id(&camera).unwrap();
    assert!(held.is_held_from_its_document());
    assert_eq!(held.node_count(), 3);
    assert_eq!(
        the_comps_lifted_out_of(held.to_json().unwrap())["links"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(the_record_of(state_directory.path(), &camera).is_failed());
}

/// A node of a type its node code did not describe renders the value on each input apart from
/// its config as it did before a node held one map of input values: an exposed config field is
/// config, and every other value is on an input the placeholder gives it.
#[test]
#[serial]
fn a_node_of_a_type_not_described_renders_each_value_not_known_as_config_on_an_input() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let mut graph = the_graph_of_a_comp_naming_a_type_not_described("camera");
    graph["nodes"][1]["exposed_config_fields"] = serde_json::json!(["strength"]);
    graph["nodes"][1]["input_values"]["gain"] = serde_json::json!(2);
    let project = ProjectWithGraphDocuments::holding(graph);
    let camera = project.project_id_of("camera");

    a_project_opened_on(&runner, &project);

    let render = runner
        .loaded_project_of_the_id(&camera)
        .unwrap()
        .to_json()
        .map(the_comps_lifted_out_of)
        .unwrap();
    let absent = render["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["name"] == "absent")
        .expect("the node of the type not described renders");
    assert_eq!(
        absent["input_values"],
        serde_json::json!({"strength": 3, "gain": 2})
    );
    let inputs: Vec<&str> = absent["ports"]["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|port| port["name"].as_str())
        .collect();
    assert_eq!(inputs, ["gain", "strength"]);
}

/// The graph of a comp named `comp_name`: a source linked into a sink, and with
/// `holding_a_link_into_a_port_the_sink_has_not` a second link into an input the sink does
/// not have, each node by a UUID of its own.
fn the_graph_of_a_source_linked_into_a_sink(
    comp_name: &str,
    holding_a_link_into_a_port_the_sink_has_not: bool,
) -> serde_json::Value {
    let mut links = vec![serde_json::json!({
        "source": {"node": "source", "port": "out1"},
        "target": {"node": "sink", "port": "in1"},
    })];
    if holding_a_link_into_a_port_the_sink_has_not {
        links.push(serde_json::json!({
            "source": {"node": "source", "port": "out2"},
            "target": {"node": "sink", "port": "no_such_input"},
        }));
    }
    serde_json::json!({
        "project_id": comp_name,
        "nodes": [{
            "id": "7d3f1c1e-0a8b-4f3e-9a51-6c2b8f0e4a11",
            "name": "source",
            "type": MockOutputOnlyNode::Node::node_class_import_path().as_str(),
        }, {
            "id": "1b9e6a52-3c4d-4e8f-8b07-2d5a9c1f7e33",
            "name": "sink",
            "type": crate::core::test_support::MockInputOnlyNode::Node::node_class_import_path().as_str(),
        }],
        "links": links,
    })
}

/// A recorded comp whose document holds a link its validation refuses opens running, with that
/// link shown failed on the link, never wired, and every other node and link running.
///
/// Mental-revert: holding the project while it holds a link set aside lists it failed.
#[test]
#[serial]
fn a_comp_whose_graph_holds_a_link_its_validation_refuses_runs_with_that_link_shown_failed() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_source_linked_into_a_sink(
        "camera", true,
    ));
    let camera = project.project_id_of("camera");

    let opened = a_project_opened_on(&runner, &project);

    assert_eq!(
        opened
            .comps
            .iter()
            .map(|loaded_project| (loaded_project.project_id.as_str(), loaded_project.state))
            .collect::<Vec<_>>(),
        [(camera.as_str(), Some(OpenProjectListingState::Running))],
        "{opened:?}"
    );
    let running = runner.loaded_project_of_the_id(&camera).unwrap();
    assert!(!running.is_held_from_its_document());
    assert_eq!(running.node_count(), 2);
    let rendered = the_comps_lifted_out_of(running.to_json().unwrap());
    let links = rendered["links"].as_array().unwrap();
    assert_eq!(links.len(), 2, "{rendered}");
    let set_aside = links
        .iter()
        .find(|link| link["target"]["port"] == "no_such_input")
        .unwrap_or_else(|| panic!("the refused link is shown: {rendered}"));
    assert_eq!(set_aside["state"], "error", "{rendered}");
    assert!(
        set_aside["error_reason"]
            .as_str()
            .is_some_and(|why| why.contains("no_such_input")),
        "{rendered}"
    );
    let listed = runner
        .list_open_projects()
        .into_iter()
        .find(|listed| listed.project_id == camera)
        .unwrap();
    assert_eq!(listed.state, OpenProjectListingState::Running, "{listed:?}");
    assert_eq!(listed.failed_because, None);
    assert_eq!(listed.condition.load, ProjectLoadOnTheWire::Loaded);
    assert!(!the_record_of(state_directory.path(), &camera).is_failed());
}

#[test]
#[serial]
fn an_edit_of_a_project_holding_a_link_set_aside_keeps_it_and_refuses_a_new_link_its_validation_refuses()
 {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_source_linked_into_a_sink(
        "camera", true,
    ));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let held = runner.loaded_project_of_the_id(&camera).unwrap();

    let mut renamed_sink = the_graph_of_a_source_linked_into_a_sink("camera", true);
    renamed_sink["nodes"][1]["name"] = serde_json::json!("drain");
    for link in renamed_sink["links"].as_array_mut().unwrap() {
        link["target"]["node"] = serde_json::json!("drain");
    }
    held.reconcile_the_live_graph_to_the_graph_document_from_synchronous_code(
        renamed_sink,
        LinksAReconcileMakes::ThoseTheLiveGraphKeptThoughConnectRefusesThem,
    )
    .expect("an edit keeps the link already set aside");
    assert!(
        the_comps_lifted_out_of(held.to_json().unwrap())["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|link| link["state"] == "error"),
        "the link set aside is kept"
    );

    let mut a_second_refused_link = the_graph_of_a_source_linked_into_a_sink("camera", true);
    a_second_refused_link["links"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "source": {"node": "source", "port": "out1"},
            "target": {"node": "sink", "port": "another_missing_input"},
        }));
    let refusal = held
        .reconcile_the_live_graph_to_the_graph_document_from_synchronous_code(
            a_second_refused_link,
            LinksAReconcileMakes::ThoseTheLiveGraphKeptThoughConnectRefusesThem,
        )
        .expect_err("a new link its validation refuses is refused")
        .to_string();
    assert!(refusal.contains("another_missing_input"), "{refusal}");

    held.reconcile_the_live_graph_to_the_graph_document_from_synchronous_code(
        the_graph_of_a_source_linked_into_a_sink("camera", false),
        LinksAReconcileMakes::ThoseTheLiveGraphKeptThoughConnectRefusesThem,
    )
    .expect("taking the refused link out is an edit");
    assert_eq!(
        the_comps_lifted_out_of(held.to_json().unwrap())["links"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

/// A function node added to a running stream with an input no link, pin or default gives a value
/// leaves the stream running, and its graph names the input on the node, which holds until the
/// input has a value.
///
/// Mental-revert: refusing the project's start over such an input fails a
/// project whose every edit the runtime accepted.
#[test]
#[serial]
fn a_function_node_input_no_value_reaches_waits_on_its_node_and_the_project_runs() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let held = runner.loaded_project_of_the_id(&camera).unwrap();
    held.node_types_this_project_resolves()
        .register_a_type_described_in_this_projects_node_interpreter(
            crate::core::compiler::compiler_ops::function_node_island::tests::a_function_node_type(
                "test_ops:remap",
                &["x"],
                &["result"],
            ),
            crate::core::nodes::HowANodeOfADescribedTypeRuns::InsideTheReadOfEachNodeItFeeds {
                node_once_promoted_to_its_own_process: Box::new(|node| {
                    Err(Error::Configuration(format!(
                        "`{}` builds no node in this test",
                        node.id
                    )))
                }),
            },
        )
        .unwrap();
    held.add_node(crate::core::nodes::NodeSpec::new(
        NodeClassImportPath::new("test_ops:remap").unwrap(),
        serde_json::Value::Null,
    ))
    .unwrap();

    assert_eq!(
        runner
            .list_open_projects()
            .into_iter()
            .map(|listed| (listed.project_id, listed.state))
            .collect::<Vec<_>>(),
        [(camera.clone(), OpenProjectListingState::Running)]
    );
    let rendered = the_comps_lifted_out_of(held.to_json().unwrap());
    let remap = rendered["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["type"] == "test_ops:remap")
        .unwrap_or_else(|| panic!("the function node is drawn: {rendered}"));
    assert_eq!(
        remap["inputs_waiting_for_a_value"],
        serde_json::json!(["x"]),
        "{rendered}"
    );
    assert!(!the_record_of(state_directory.path(), &camera).is_failed());
}

#[test]
#[serial]
fn a_reload_once_its_document_names_only_described_types_loads_the_failed_comp_again() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(
        the_graph_of_a_comp_naming_a_type_not_described("camera"),
    );
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let held = runner.loaded_project_of_the_id(&camera).unwrap();

    project.write_the_graph_document(the_graph_of_a_comp_named("camera"));
    the_project_reloaded(&runner, &project);

    let loaded_again = runner.loaded_project_of_the_id(&camera).unwrap();
    assert!(!Arc::ptr_eq(&held, &loaded_again));
    assert_eq!(
        loaded_again.why_its_graph_as_held_keeps_this_comp_from_running(),
        None
    );
    assert!(
        !loaded_again.is_held_from_its_document(),
        "a comp that failed in a project its open runs is loaded again running"
    );
    assert!(!the_record_of(state_directory.path(), &camera).is_failed());
}

/// A recorded comp whose document links a node into the `value` of its top-level `GraphInput`,
/// a setting, runs with that link set aside, naming the setting, and the rest of its graph
/// loaded.
///
/// Mental-revert: without the setting rule in the document's validation, the link is first
/// refused at its connect, after the load added the graph's nodes, and the comp fails.
#[test]
#[serial]
fn a_recorded_comp_linking_into_a_graph_inputs_value_runs_with_that_link_set_aside() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let mut graph = the_graph_of_a_source_linked_into_a_sink("camera", false);
    graph["nodes"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "5e8c2b7a-1d4f-4c6e-9a3b-8f2d6c1e7a54",
            "name": "echo",
            "type": crate::core::graph::graph_interface_resolution::GRAPH_INPUT_NODE_TYPE,
            "input_values": {"port": "echo", "pin_type": {"type": "string"}},
        }));
    graph["links"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "source": {"node": "source", "port": "out1"},
            "target": {"node": "echo", "port": "value"},
        }));
    let project = ProjectWithGraphDocuments::holding(graph);
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);

    let running = runner.loaded_project_of_the_id(&camera).unwrap();
    assert!(
        !running.is_held_from_its_document(),
        "a link set aside keeps nothing from running"
    );
    assert_eq!(running.node_count(), 3);
    let rendered = the_comps_lifted_out_of(running.to_json().unwrap());
    assert!(
        rendered["links"].as_array().unwrap().iter().any(|link| {
            link["state"] == "error"
                && link["error_reason"]
                    .as_str()
                    .is_some_and(|why| why.contains("input `value` of `echo`, which takes no wire"))
        }),
        "{rendered}"
    );
    let links_loaded: Vec<&serde_json::Value> = rendered["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|link| link["state"] != "error")
        .collect();
    assert_eq!(links_loaded.len(), 1, "{rendered}");
    assert_eq!(links_loaded[0]["target"]["node"], "sink", "{rendered}");
}

#[test]
#[serial]
fn a_comp_whose_load_is_refused_is_held_from_its_document_reading_none_of_its_node_code() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let mut graph = the_graph_of_a_comp_named("camera");
    graph["nodes"] = serde_json::json!([{
        "name": "source",
        "type": crate::core::test_support::MockSourceTakingOneSetting::Node::node_class_import_path().as_str(),
        "input_values": {"frame_height": 480},
    }]);
    let project = ProjectWithGraphDocuments::holding(graph);
    let camera = project.project_id_of("camera");

    let run = runner
        .load_the_project_off_its_queue(project.run_request())
        .expect("a refused load is a failed project, not a refused run");

    let (loaded_project, failed_because) = the_one_failed_project_of(&run);
    assert_eq!(loaded_project.project_id, camera);
    assert!(failed_because.contains("frame_height"), "{failed_because}");
    let held = runner
        .loaded_project_of_the_id(&camera)
        .expect("the stream is held from its document, its graph there to read and edit");
    assert!(held.is_held_from_its_document() && held.runtime_context.lock().is_none());
    assert_eq!(held.node_count(), 1, "every node of its document is held");
    assert!(
        held.node_types_this_project_resolves()
            .why_every_node_type_is_held_as_a_placeholder()
            .is_some_and(|why| why == failed_because),
        "every node type is held as a placeholder, for why the load was refused"
    );
    assert_eq!(
        the_record_of(state_directory.path(), &camera)
            .failed_because
            .as_deref(),
        Some(failed_because)
    );
    let listed = runner
        .list_open_projects()
        .into_iter()
        .find(|listed| listed.project_id == camera)
        .unwrap();
    assert_eq!(listed.state, OpenProjectListingState::Failed);
    assert_eq!(listed.node_count, Some(1), "{listed:?}");
}

/// A natively registered function node type, `Switch`, whose `result` carries Records, so a
/// project's document names it without a node interpreter describing it.
fn a_native_function_node_type_of_records() -> NodeClassImportPath {
    use crate::core::descriptors::{
        FunctionNodeLanguage, NodeClassShortName, NodeDescriptor, NodeKind, PortDescriptor,
    };
    let switch_type = NodeClassImportPath::new(format!("{}::Switch", module_path!())).unwrap();
    static REGISTERED_ONCE_PER_PROCESS: std::sync::Once = std::sync::Once::new();
    REGISTERED_ONCE_PER_PROCESS.call_once(|| {
        let mut switch = NodeDescriptor::new(
            NodeClassShortName::new("Switch").unwrap(),
            switch_type.clone(),
            "a fixture",
        )
        .with_output(
            PortDescriptor::new(
                "result",
                "",
                true,
                PinDeclaration::exactly(PinType::String {}),
            )
            .with_delivery_profile("newest"),
        );
        switch.node_kind = NodeKind::Function {
            language: FunctionNodeLanguage::Python,
        };
        crate::core::nodes::NODE_REGISTRY
            .register_with_a_constructor_for_a_test(
                switch,
                Box::new(|_node| Err(Error::NotSupported("a fixture runs no node".to_owned()))),
            )
            .expect("register the fixture node type");
    });
    switch_type
}

/// A recorded comp whose document feeds a function node island into a view of its project,
/// which runs in the app process and which the function node pool does not evaluate, opens
/// running with that link shown failed for why, and every other node and link running.
///
/// Mental-revert: refusing the saved link at the load fails the project's open, and connecting it
/// fails the project at its start.
#[test]
#[serial]
fn a_recorded_comp_whose_document_feeds_an_island_into_the_app_process_opens_running() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let mut document = the_graph_of_a_source_linked_into_a_sink("camera", false);
    document["nodes"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "5e2a7c90-6b1d-4f4a-9c3e-8d7f2a1b0c55",
            "name": "switch",
            "type": a_native_function_node_type_of_records().as_str(),
        }));
    document["nodes"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "0c6f3d2e-9b1a-4e7d-8f2c-5a4b3c2d1e0f",
            "name": "program",
            "type": format!("{TEST_PROJECT_NAME}:program"),
        }));
    document["links"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "source": {"node": "switch", "port": "result"},
            "target": {"node": "program", "port": "in1"},
        }));
    let project = ProjectWithGraphDocuments::holding(document);
    crate::core::test_support::a_view_reading_records_in(project.path(), "program");
    let camera = project.project_id_of("camera");
    let opened = a_project_opened_on(&runner, &project);

    let running = runner.loaded_project_of_the_id(&camera).unwrap();
    let the_island_link_is_shown_failed = |graph: &serde_json::Value| {
        let links = graph["links"].as_array().unwrap();
        assert_eq!(links.len(), 2, "{graph}");
        let set_aside = links
            .iter()
            .find(|link| link["source"]["node"] == "switch")
            .unwrap_or_else(|| panic!("the island link is shown: {graph}"));
        assert_eq!(set_aside["state"], "error", "{graph}");
        assert!(
            set_aside["error_reason"]
                .as_str()
                .is_some_and(|why| why.contains("runs in the app process")),
            "{graph}"
        );
    };
    the_island_link_is_shown_failed(&the_comps_lifted_out_of(running.to_json().unwrap()));
    let listed = runner
        .list_open_projects()
        .into_iter()
        .find(|listed| listed.project_id == camera)
        .unwrap();
    assert_eq!(listed.state, OpenProjectListingState::Running, "{listed:?}");
    assert_eq!(listed.failed_because, None);
    assert_eq!(
        opened
            .comps
            .iter()
            .map(|loaded_project| (loaded_project.project_id.as_str(), loaded_project.state))
            .collect::<Vec<_>>(),
        [(camera.as_str(), Some(OpenProjectListingState::Running))],
        "{opened:?}"
    );
    assert!(!the_record_of(state_directory.path(), &camera).is_failed());
}

/// Two shader nodes reading each other's Image beside an independent node start: the project runs,
/// the two are failed on their nodes, naming the cycle, with their links unwired, and the other
/// node runs; taking the way back out live builds the two, which the fixture's evaluator refuses.
///
/// Mental-revert: refusing the compile over the cycle fails the project's start.
#[test]
#[serial]
fn shader_nodes_in_a_cycle_fail_on_their_nodes_and_the_project_runs() {
    use crate::core::compiler::compiler_ops::shader_node_island_program::tests::shader_program;
    use crate::core::descriptors::{NodeClassShortName, NodeDescriptor, NodeKind, PortDescriptor};
    use crate::core::{InputLinkPortRef, OutputLinkPortRef};
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_source_linked_into_a_sink(
        "camera", false,
    ));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let held = runner.loaded_project_of_the_id(&camera).unwrap();
    held.end_its_run_holding_the_graph()
        .expect("the comp's run ends, its graph held to edit before its next start");
    let mut blur = NodeDescriptor::new(
        NodeClassShortName::new("blur").unwrap(),
        NodeClassImportPath::new("test_shaders:blur").unwrap(),
        "a shader node type for a test",
    )
    .with_input(
        PortDescriptor::new(
            "image",
            "",
            true,
            PinDeclaration::exactly(PinType::Texture {
                pixel_formats: Vec::new(),
            }),
        )
        .with_delivery_profile("newest"),
    )
    .with_output(PortDescriptor::new(
        "result",
        "",
        true,
        PinDeclaration::exactly(PinType::Texture {
            pixel_formats: Vec::new(),
        }),
    ));
    blur.node_kind = NodeKind::Shader;
    held.node_types_this_project_resolves()
        .register_a_type_described_in_this_projects_node_interpreter(
            blur,
            crate::core::nodes::HowANodeOfADescribedTypeRuns::OnTheNativeShaderEvaluatorOfItsIsland {
                shader_node_program: shader_program(
                    "blur",
                    "return image.sample(float2(0.5, 0.5));",
                    &["image"],
                    &[],
                ),
                evaluator_of_the_island_it_hosts: Box::new(|node| {
                    Err(Error::Configuration(format!(
                        "`{}` builds no node in this test",
                        node.id
                    )))
                }),
            },
        )
        .unwrap();
    let a_blur = || {
        held.add_node(crate::core::nodes::NodeSpec::new(
            NodeClassImportPath::new("test_shaders:blur").unwrap(),
            serde_json::Value::Null,
        ))
        .unwrap()
    };
    let (first, second) = (a_blur(), a_blur());
    held.connect(
        OutputLinkPortRef::new(first.clone(), "result"),
        InputLinkPortRef::new(second.clone(), "image"),
    )
    .unwrap();
    let way_back = held
        .connect(
            OutputLinkPortRef::new(second.clone(), "result"),
            InputLinkPortRef::new(first.clone(), "image"),
        )
        .unwrap();

    held.start()
        .expect("a cycle of shader nodes fails its nodes, not the stream's start");
    let why_each_node_failed = || -> BTreeMap<(bool, String), serde_json::Value> {
        the_comps_lifted_out_of(held.to_json().unwrap())["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| {
                (
                    (
                        node["type"] == "test_shaders:blur",
                        node["name"].as_str().unwrap().to_owned(),
                    ),
                    node["components"]["failed_because"].clone(),
                )
            })
            .collect()
    };
    let the_shader_nodes_failed_because = || -> Vec<serde_json::Value> {
        why_each_node_failed()
            .into_iter()
            .filter(|((is_a_shader_node, _), _)| *is_a_shader_node)
            .map(|(_, why)| why)
            .collect()
    };
    let failed = why_each_node_failed();
    let shader_nodes_failed_because = the_shader_nodes_failed_because();
    assert_eq!(shader_nodes_failed_because.len(), 2, "{failed:?}");
    for why in &shader_nodes_failed_because {
        assert!(
            why.as_str()
                .is_some_and(|why| why.contains("To fix: break the cycle")),
            "{failed:?}"
        );
    }
    let failed_node_kinds: Vec<DiagnosticKindOnTheWire> = held
        .diagnostics_of_its_nodes()
        .into_iter()
        .map(|diagnostic| diagnostic.kind)
        .filter(|kind| *kind == DiagnosticKindOnTheWire::ShaderNodeInACycle)
        .collect();
    assert_eq!(
        failed_node_kinds.len(),
        2,
        "each shader node of the cycle is answered as failed in a cycle: {failed:?}"
    );
    assert_eq!(
        failed.iter().filter(|(_, why)| why.is_null()).count(),
        2,
        "the source and the sink run: {failed:?}"
    );
    let rendered = the_comps_lifted_out_of(held.to_json().unwrap());
    assert!(
        rendered["links"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|link| link["source"]["node"] != "source")
            .all(|link| link["state"] != "wired"),
        "{rendered}"
    );

    let built = held
        .disconnect(&way_back)
        .expect_err("the fixture's evaluator builds nothing");
    assert!(
        built.to_string().contains("builds no node in this test"),
        "taking the way back out builds the two: {built}"
    );
    assert!(!the_record_of(state_directory.path(), &camera).is_failed());
}

/// A saved project whose document places a built-in this runtime does not register, such as
/// `ChannelsToRecords` or `RecordsToChannels`, opens: its comp is held from its document, the
/// node held as written in the `Error` state with the values it holds, and `graph` names its type.
///
/// Mental-revert: refusing the open of a project whose load is refused leaves no comp held,
/// so `graph` has no node to name the type.
#[test]
#[serial]
fn a_saved_graph_placing_a_built_in_this_runtime_lacks_opens_holding_it_in_error() {
    for removed_node_type in [
        "tatolab.sdk:ChannelsToRecords",
        "tatolab.sdk:RecordsToChannels",
    ] {
        let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
        let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
        let mut graph = the_graph_of_a_comp_named("camera");
        graph["nodes"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "name": "removed",
                "type": removed_node_type,
                "input_values": {"channel_names": ["level"]},
            }));
        let project = ProjectWithGraphDocuments::holding(graph);
        let camera = project.project_id_of("camera");

        a_project_opened_on(&runner, &project);

        let held = runner
            .loaded_project_of_the_id(&camera)
            .expect("the stream is held from its document");
        assert!(held.is_held_from_its_document(), "{removed_node_type}");
        let render = the_comps_lifted_out_of(held.to_json().unwrap());
        let removed = render["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["name"] == "removed")
            .unwrap_or_else(|| panic!("`graph` shows no node `removed`: {render}"));
        assert_eq!(removed["type"], removed_node_type, "{removed}");
        assert_eq!(removed["components"]["state"], "Error", "{removed}");
        assert_eq!(
            removed["input_values"],
            serde_json::json!({"channel_names": ["level"]}),
            "{removed}"
        );
        let listed = runner
            .list_open_projects()
            .into_iter()
            .find(|listed| listed.project_id == camera)
            .unwrap();
        assert_eq!(listed.state, OpenProjectListingState::Failed);
        assert!(
            listed
                .failed_because
                .as_deref()
                .is_some_and(|why| why.contains(&format!("`{removed_node_type}`"))),
            "{listed:?}"
        );
    }
}
