// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::descriptors::{NodeClassShortName, NodeDescriptor, PortDescriptor};
use crate::core::descriptors::{PinDeclaration, PinType};
use crate::core::graph::graph_snapshot::GraphSnapshot;
use crate::core::nodes::{NODE_REGISTRY, NodeSpec};
use crate::core::runtime::a_project_on_disk_for_a_test::{
    options_loading_a_comp_of_the_test_project_at, options_loading_a_comp_of_the_test_project_in,
};
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use crate::core::runtime::{
    LoadedProjectInThisRuntime, OptionsForLoadingOneProject, ProjectLoadObservingInterrupts,
    Runner, TheMachinesShutdownEscalationClearedOnDrop,
};
use crate::core::test_support::{
    THE_REFUSAL_OF_A_PORT_DECLARED_BY_FAMILY, a_view_that_does_not_open_in,
};
use serial_test::serial;

#[test]
fn each_import_folders_node_types_are_described_apart_from_the_projects_own() {
    let node_type = |path: &str| NodeClassImportPath::new(path).unwrap();

    let groups = node_types_grouped_by_the_import_folder_holding_their_code(&[
        node_type("nodes.cell:Own"),
        node_type("imports/robot-arm/nodes.arm:Grade"),
        node_type("tatolab.testpattern:TestPattern"),
        node_type("imports/robot-arm/imports/claws/nodes.gripper:Gripper"),
        node_type("imports/robot-arm/arm_helpers:Helped"),
    ]);

    assert_eq!(
        groups,
        vec![
            vec![
                node_type("nodes.cell:Own"),
                node_type("tatolab.testpattern:TestPattern"),
            ],
            vec![
                node_type("imports/robot-arm/nodes.arm:Grade"),
                node_type("imports/robot-arm/arm_helpers:Helped"),
            ],
            vec![node_type(
                "imports/robot-arm/imports/claws/nodes.gripper:Gripper"
            )],
        ]
    );
}

#[test]
fn a_second_lend_directory_is_refused_and_the_first_kept() {
    let lend_directory_of_the_engine =
        RuntimeUnitPathTheHostHandsTheEngineOnce::naming("the lend directory");
    lend_directory_of_the_engine
        .set("/first/lend".into())
        .expect("the first lend directory");

    let refusal = lend_directory_of_the_engine
        .set("/second/lend".into())
        .expect_err("a second lend directory is refused");

    assert!(refusal.to_string().contains("/first/lend"), "{refusal}");
    assert!(refusal.to_string().contains("/second/lend"), "{refusal}");
    assert_eq!(
        lend_directory_of_the_engine.get(),
        Some(Path::new("/first/lend"))
    );
}

const LEND_DIRECTORY_FOR_TEST: &str = "/opt/tatolab/lib/tatolab/lend";

fn import_path(path: &str) -> NodeClassImportPath {
    NodeClassImportPath::new(path).expect("the test path names a class")
}

/// A Rust-grammar type registered by its descriptor alone, which no load
/// describes.
fn a_rust_type_registered_as(short_name: &str) -> NodeClassImportPath {
    let rust_type = import_path(&format!("{}::{short_name}", module_path!()));
    let _ = NODE_REGISTRY.register_descriptor_only(
        NodeDescriptor::new(
            NodeClassShortName::new(short_name).unwrap(),
            rust_type.clone(),
            "a launch-record test double",
        )
        .with_output(PortDescriptor::new(
            "video",
            "",
            false,
            PinDeclaration::exactly(PinType::Texture {
                pixel_formats: Vec::new(),
            }),
        )),
    );
    rust_type
}

fn a_graph_of(node_types: &[&NodeClassImportPath]) -> GraphSnapshot {
    let nodes: Vec<_> = node_types
            .iter()
            .enumerate()
            .map(|(node_index, node_type)| {
                serde_json::json!({"name": format!("node-{node_index}"), "type": node_type.as_str()})
            })
            .collect();
    GraphSnapshot::from_graph_document(serde_json::json!({ "nodes": nodes }))
        .expect("the test graph reads")
}

fn a_project_with_no_environment(project_directory: &Path) -> OptionsForLoadingOneProject {
    options_loading_a_comp_of_the_test_project_at(project_directory, "main")
}

/// A project directory holding a stand-in venv interpreter that answers
/// every describe with `described_node_types`.
fn a_project_whose_interpreter_describes(
    described_node_types: serde_json::Value,
) -> (tempfile::TempDir, ProjectEnvironment) {
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let interpreter = project_directory.path().join("stub-python");
    let describe_document = serde_json::json!({
        "described_node_types": described_node_types,
        "refused_node_types": [],
    });
    crate::core::test_support::write_an_executable_script_from_a_child_process(
        &interpreter,
        &format!("#!/bin/sh\ncat <<'DESCRIBED'\n{describe_document}\nDESCRIBED\n"),
    );
    let project_environment = ProjectEnvironment {
        project_directory: project_directory.path().to_path_buf(),
        interpreter,
    };
    (project_directory, project_environment)
}

/// A project directory holding a stand-in interpreter that hangs at import.
fn a_project_whose_interpreter_hangs() -> (tempfile::TempDir, ProjectEnvironment) {
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let interpreter = project_directory.path().join("stub-python");
    crate::core::test_support::write_an_executable_script_from_a_child_process(
        &interpreter,
        "#!/bin/sh\nsleep 30 &\nwait\n",
    );
    let project_environment = ProjectEnvironment {
        project_directory: project_directory.path().to_path_buf(),
        interpreter,
    };
    (project_directory, project_environment)
}

fn a_described_type(node_type: &NodeClassImportPath, input_port: &str) -> serde_json::Value {
    serde_json::json!({
        "import_path": node_type.as_str(),
        "short_name": "Blur",
        "description": "blurs",
        "kind": "process",
        "execution": {"mode": "reactive"},
        "scheduling_priority": null,
        "paced_by_real_time": false,
        "input_ports": [{"name": input_port, "description": "", "pin_declaration": {"pin_type": {"kind": "is", "pin_type": {"type": "string"}}, "flow": "stream"}, "delivery_profile": "newest"}],
        "output_ports": [],
    })
}

fn input_port_names_the_comp_resolves_for(
    loaded_project: &LoadedProjectInThisRuntime,
    node_type: &NodeClassImportPath,
) -> Vec<String> {
    loaded_project
        .node_types_this_project_resolves()
        .descriptor(node_type)
        .expect("the project resolves the type")
        .inputs
        .into_iter()
        .map(|port| port.name)
        .collect()
}

fn the_refusal_of(load: Result<Arc<LoadedProjectInThisRuntime>>, why_it_is_refused: &str) -> Error {
    match load {
        Ok(loaded_project) => panic!(
            "the project `{}` loaded, and {why_it_is_refused}",
            loaded_project.project_id()
        ),
        Err(refusal) => refusal,
    }
}

fn refused_node_types(refusal: Error) -> (Vec<NodeClassImportPath>, String) {
    match refusal {
        Error::NodeTypesNotDescribed {
            node_types,
            refusal,
        } => (node_types, refusal),
        other => panic!("expected NodeTypesNotDescribed, got {other:?}"),
    }
}

#[test]
#[serial]
fn a_loaded_project_keeps_the_project_environment_it_was_given() {
    let rust_type = a_rust_type_registered_as("RecordedEnvironmentSource");
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let project_environment = ProjectEnvironment {
        project_directory: project_directory.path().to_path_buf(),
        interpreter: project_directory.path().join(".venv/bin/python"),
    };
    let project_directory_of_the_project_with_no_environment =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().unwrap();

    let loaded_project = runner
        .load_comp_from_graph_snapshot(
            &a_graph_of(&[&rust_type]),
            options_loading_a_comp_of_the_test_project_in(project_environment.clone(), "main"),
        )
        .expect("a graph of Rust types loads");

    assert_eq!(
        loaded_project.project_environment(),
        Some(&project_environment)
    );
    assert_eq!(
        loaded_project.project_directory(),
        project_environment.project_directory
    );
    let project_with_no_environment = runner
        .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
            project_directory_of_the_project_with_no_environment.path(),
            "no-environment",
        ))
        .expect("an empty project loads");
    assert_eq!(project_with_no_environment.project_environment(), None);
}

/// A Rust type is never described, so a graph naming only Rust types
/// loads with no environment and starts no interpreter.
#[test]
#[serial]
fn a_graph_of_rust_types_needs_no_comp_environment() {
    let rust_type = a_rust_type_registered_as("NoEnvironmentSource");
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");

    Runner::new()
        .unwrap()
        .load_comp_from_graph_snapshot(
            &a_graph_of(&[&rust_type]),
            a_project_with_no_environment(project_directory.path()),
        )
        .expect("a graph of Rust types loads with no environment");
}

#[test]
#[serial]
fn a_load_naming_a_type_to_describe_with_no_environment_refuses_it_by_name() {
    let rust_type = a_rust_type_registered_as("BesideAnUndescribedType");
    let python_type = import_path("my_app.load_with_no_environment:Blur");
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().unwrap();

    let refusal = the_refusal_of(
        runner.load_comp_from_graph_snapshot(
            &a_graph_of(&[&rust_type, &python_type]),
            a_project_with_no_environment(project_directory.path()),
        ),
        "a type to describe needs an environment",
    );

    let (node_types, refusal) = refused_node_types(refusal);
    assert_eq!(node_types, [python_type]);
    assert!(refusal.contains("no project environment"), "{refusal}");
    assert!(
        runner.ids_of_the_loaded_projects().is_empty(),
        "a refused load adds no project"
    );
}

/// A host whose user interrupts a load mid-describe — a module that hangs
/// at import — with a machine shutdown gets the load back long before the
/// describe's bound, and the project is never loaded.
#[test]
#[serial]
fn a_load_a_machine_shutdown_interrupts_mid_describe_returns_and_loads_nothing() {
    let _machine_level_cleared =
        TheMachinesShutdownEscalationClearedOnDrop::clear_now_and_on_drop();
    let python_type = import_path("my_app.hangs_at_import:Blur");
    let (_project_directory, project_environment) = a_project_whose_interpreter_hangs();
    let runner = Runner::new().unwrap();
    runner
        .set_node_interpreter_lend_directory(LEND_DIRECTORY_FOR_TEST.into())
        .expect("the runner's first lend directory");
    let started = std::time::Instant::now();

    let interrupter = std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(300));
        crate::core::runtime::request_the_shutdown_of_every_loaded_project(
            "the test interrupts the load",
        )
        .expect("the machine's shutdown is requested");
    });
    let load_outcome = runner
        .load_comp_from_graph_snapshot_unless_a_machine_shutdown_is_requested(
            &a_graph_of(&[&python_type]),
            options_loading_a_comp_of_the_test_project_in(project_environment, "main"),
        )
        .expect("a load a machine shutdown cut short is abandoned without a refusal");
    interrupter.join().unwrap();

    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "the load held its host's interrupt for the describe's whole bound"
    );
    assert!(matches!(
        load_outcome,
        ProjectLoadObservingInterrupts::AbandonedForAnInterrupt
    ));
    assert!(runner.ids_of_the_loaded_projects().is_empty());
}

/// An interrupt belongs to the project whose load it cut short: the next
/// load into the same runtime describes as if none had happened.
#[test]
#[serial]
fn a_load_after_one_a_machine_shutdown_interrupted_describes_normally() {
    let interrupted_type = import_path("my_app.hangs_before_a_later_load:Blur");
    let later_type = import_path("my_app.described_after_an_interrupted_load:Blur");
    let (_hanging_project, hanging_environment) = a_project_whose_interpreter_hangs();
    let runner = Runner::new().unwrap();
    runner
        .set_node_interpreter_lend_directory(LEND_DIRECTORY_FOR_TEST.into())
        .expect("the runner's first lend directory");
    {
        let _machine_level_cleared =
            TheMachinesShutdownEscalationClearedOnDrop::clear_now_and_on_drop();
        let interrupter = std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(300));
            crate::core::runtime::request_the_shutdown_of_every_loaded_project(
                "the test interrupts the load",
            )
            .expect("the machine's shutdown is requested");
        });
        let interrupted = runner
            .load_comp_from_graph_snapshot_unless_a_machine_shutdown_is_requested(
                &a_graph_of(&[&interrupted_type]),
                options_loading_a_comp_of_the_test_project_in(hanging_environment, "main"),
            )
            .expect("the interrupted load is abandoned");
        interrupter.join().unwrap();
        assert!(matches!(
            interrupted,
            ProjectLoadObservingInterrupts::AbandonedForAnInterrupt
        ));
    }

    let (_later_project, later_environment) = a_project_whose_interpreter_describes(
        serde_json::json!([a_described_type(&later_type, "video")]),
    );
    let loaded_project = runner
        .load_comp_from_graph_snapshot(
            &a_graph_of(&[&later_type]),
            options_loading_a_comp_of_the_test_project_in(later_environment, "main"),
        )
        .expect("a later load describes its types");

    assert_eq!(
        input_port_names_the_comp_resolves_for(&loaded_project, &later_type),
        ["video"]
    );
}

/// A load naming a view that does not open beside a type its node code cannot describe refuses
/// each by name, each refusal on a line of its own after the type it refuses.
///
/// Mental-revert: refusing the view alone drops why the other type was not described.
#[test]
#[serial]
fn a_view_that_does_not_open_beside_a_type_not_described_refuses_both_with_each_refusal() {
    let python_type = import_path("my_app.beside_a_view_that_does_not_open:Blur");
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let options = a_project_with_no_environment(project_directory.path());
    let view_type = import_path(&streamlib_project_repository::the_view_type_of(
        options.project_location.project,
        "stage",
    ));
    a_view_that_does_not_open_in(project_directory.path(), "stage");

    let refusal = the_refusal_of(
        Runner::new()
            .unwrap()
            .load_comp_from_graph_snapshot(&a_graph_of(&[&view_type, &python_type]), options),
        "neither type is described",
    );

    let (node_types, refusal) = refused_node_types(refusal);
    assert_eq!(node_types, [python_type.clone(), view_type.clone()]);
    let lines: Vec<&str> = refusal.lines().collect();
    assert_eq!(
        lines.len(),
        2,
        "each refusal on a line of its own: {refusal}"
    );
    assert!(
        lines[0].starts_with(&format!("`{}`: ", python_type.as_str()))
            && lines[0].contains("no project environment")
            && !lines[0].contains(THE_REFUSAL_OF_A_PORT_DECLARED_BY_FAMILY),
        "{refusal}"
    );
    assert!(
        lines[1].starts_with(&format!(
            "`{}`: the view `{}`",
            view_type.as_str(),
            view_type.as_str()
        )) && lines[1].contains(THE_REFUSAL_OF_A_PORT_DECLARED_BY_FAMILY)
            && !lines[1].contains("no project environment"),
        "{refusal}"
    );
}

#[test]
#[serial]
fn a_load_with_no_lend_directory_refuses_a_type_to_describe_by_name() {
    let python_type = import_path("my_app.load_with_no_lend_directory:Blur");
    let (_project_directory, project_environment) =
        a_project_whose_interpreter_describes(serde_json::json!([]));

    let refusal = the_refusal_of(
        Runner::new().unwrap().load_comp_from_graph_snapshot(
            &a_graph_of(&[&python_type]),
            options_loading_a_comp_of_the_test_project_in(project_environment, "main"),
        ),
        "a type to describe needs a lend directory",
    );

    let (node_types, refusal) = refused_node_types(refusal);
    assert_eq!(node_types, [python_type]);
    assert!(refusal.contains("lend directory"), "{refusal}");
}

#[test]
#[serial]
fn a_live_add_of_an_undescribed_type_into_a_project_with_no_environment_is_refused_by_name() {
    let python_type = import_path("my_app.live_add_with_no_environment:Blur");
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().unwrap();
    let loaded_project = runner
        .load_an_empty_project(a_project_with_no_environment(project_directory.path()))
        .expect("an empty project loads");

    let refusal = loaded_project
        .add_node(NodeSpec::new(python_type.clone(), serde_json::json!({})))
        .expect_err("an undescribed type needs an environment");

    let (node_types, _) = refused_node_types(refusal);
    assert_eq!(node_types, [python_type]);
}

/// Two projects naming one class each describe it in their own interpreter
/// and keep their own description, and a live add describes a type the
/// project does not resolve yet in that project's environment alone. Nothing
/// described reaches the machine's registry.
#[test]
#[serial]
fn two_projects_describe_one_class_each_in_their_own_interpreter() {
    let loaded_type = import_path("my_app.described_by_two_projects:Blur");
    let added_live_type = import_path("my_app.described_at_a_live_add:Blur");

    let runner = Runner::new().unwrap();
    runner
        .set_node_interpreter_lend_directory(LEND_DIRECTORY_FOR_TEST.into())
        .expect("the runner's first lend directory");
    let (_first_project, first_environment) = a_project_whose_interpreter_describes(
        serde_json::json!([a_described_type(&loaded_type, "video")]),
    );
    let (_second_project, second_environment) =
        a_project_whose_interpreter_describes(serde_json::json!([
            a_described_type(&loaded_type, "frames"),
            a_described_type(&added_live_type, "audio"),
        ]));
    let first_project = runner
        .load_comp_from_graph_snapshot(
            &a_graph_of(&[&loaded_type]),
            options_loading_a_comp_of_the_test_project_in(first_environment, "first"),
        )
        .expect("the first project describes the type");
    let second_project = runner
        .load_comp_from_graph_snapshot(
            &a_graph_of(&[&loaded_type]),
            options_loading_a_comp_of_the_test_project_in(second_environment, "second"),
        )
        .expect("the second project describes the type");

    assert_eq!(
        input_port_names_the_comp_resolves_for(&first_project, &loaded_type),
        ["video"]
    );
    assert_eq!(
        input_port_names_the_comp_resolves_for(&second_project, &loaded_type),
        ["frames"]
    );

    second_project
        .add_node(NodeSpec::new(
            added_live_type.clone(),
            serde_json::json!({}),
        ))
        .expect("a live add describes the type in the second project's environment");
    assert_eq!(
        input_port_names_the_comp_resolves_for(&second_project, &added_live_type),
        ["audio"]
    );
    assert!(
        first_project
            .node_types_this_project_resolves()
            .descriptor(&added_live_type)
            .is_none(),
        "a live add into one project described its type into another"
    );
    assert!(NODE_REGISTRY.descriptor(&loaded_type).is_none());
    assert!(NODE_REGISTRY.descriptor(&added_live_type).is_none());
}

/// Whether the process `process_id` has ended — gone, or a zombie no
/// longer running.
#[cfg(unix)]
fn the_process_has_ended(process_id: libc::pid_t) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    if unsafe { libc::kill(process_id, 0) } != 0 {
        return true;
    }
    std::fs::read_to_string(format!("/proc/{process_id}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(')').map(|(_, after_the_command_name)| {
                after_the_command_name.trim_start().starts_with('Z')
            })
        })
        .unwrap_or(false)
}

/// A load refused at a link — after its interpreter described its Python
/// type and every node is in — adds no project, and nothing it spawned is
/// left running: what the describe's interpreter left behind in its
/// process group is gone with the describe.
#[cfg(unix)]
#[test]
#[serial]
fn a_load_refused_at_a_link_after_a_describe_adds_no_project_and_leaves_nothing_running() {
    let python_type = import_path("my_app.refused_at_a_link:Camera");
    let port_name_too_long_for_a_channel = "v".repeat(60);
    let display_type = import_path(&format!(
        "{}::LinkRefusedAfterADescribeDisplay",
        module_path!()
    ));
    let _ = NODE_REGISTRY.register_descriptor_only(
        NodeDescriptor::new(
            NodeClassShortName::new("LinkRefusedAfterADescribeDisplay").unwrap(),
            display_type.clone(),
            "a launch-record test double",
        )
        .with_input(PortDescriptor::new(
            "video_in",
            "",
            false,
            PinDeclaration::exactly(PinType::Texture {
                pixel_formats: Vec::new(),
            }),
        )),
    );

    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let interpreter = project_directory.path().join("stub-python");
    let left_behind_process_id_file = project_directory.path().join("left-behind.pid");
    let describe_document = serde_json::json!({
        "described_node_types": [{
            "import_path": python_type.as_str(),
            "short_name": "Camera",
            "description": "captures",
            "kind": "process",
            "execution": {"mode": "reactive"},
            "scheduling_priority": null,
            "paced_by_real_time": false,
            "input_ports": [],
            "output_ports": [{"name": port_name_too_long_for_a_channel, "description": "", "pin_declaration": {"pin_type": {"kind": "is", "pin_type": {"type": "texture"}}, "flow": "stream"}}],
        }],
        "refused_node_types": [],
    });
    crate::core::test_support::write_an_executable_script_from_a_child_process(
        &interpreter,
        &format!(
            "#!/bin/sh\nsleep 30 </dev/null >/dev/null 2>&1 &\necho $! > '{}'\n\
                 cat <<'DESCRIBED'\n{describe_document}\nDESCRIBED\n",
            left_behind_process_id_file.display()
        ),
    );
    let project_environment = ProjectEnvironment {
        project_directory: project_directory.path().to_path_buf(),
        interpreter,
    };
    let runner = Runner::new().unwrap();
    runner
        .set_node_interpreter_lend_directory(LEND_DIRECTORY_FOR_TEST.into())
        .expect("the runner's first lend directory");

    let refusal = the_refusal_of(
        runner.load_comp_from_graph_snapshot(
            &GraphSnapshot::from_graph_document(serde_json::json!({
                "nodes": [
                    {"name": "camera", "type": python_type.as_str()},
                    {"name": "display", "type": display_type.as_str()}
                ],
                "links": [{
                    "source": {"node": "camera", "port": port_name_too_long_for_a_channel},
                    "target": {"node": "display", "port": "video_in"}
                }]
            }))
            .expect("the test graph reads"),
            options_loading_a_comp_of_the_test_project_in(project_environment, "main"),
        ),
        "the engine refuses the link",
    );

    assert!(
        matches!(refusal, Error::InvalidLink(_)),
        "the load must be refused at the link, after the describe: {refusal:?}"
    );
    assert!(runner.ids_of_the_loaded_projects().is_empty());
    let left_behind_process_id: libc::pid_t = std::fs::read_to_string(&left_behind_process_id_file)
        .expect("the describe's interpreter ran")
        .trim()
        .parse()
        .expect("a process id");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !the_process_has_ended(left_behind_process_id) {
        assert!(
            std::time::Instant::now() < deadline,
            "a process the refused load's describe left behind is still running"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A project directory holding a stand-in interpreter that answers a
/// describe of the installed modules with `installed_modules_document`,
/// and every other describe with an empty document.
fn a_project_whose_installed_modules_describe_as(
    installed_modules_document: serde_json::Value,
) -> (tempfile::TempDir, ProjectEnvironment) {
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let interpreter = project_directory.path().join("stub-python");
    let empty_document = serde_json::json!({
        "described_node_types": [],
        "refused_node_types": [],
    });
    crate::core::test_support::write_an_executable_script_from_a_child_process(
        &interpreter,
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n*--describe-installed-modules*)\n\
                 cat <<'DESCRIBED'\n{installed_modules_document}\nDESCRIBED\n;;\n\
                 *)\ncat <<'DESCRIBED'\n{empty_document}\nDESCRIBED\n;;\nesac\n"
        ),
    );
    let project_environment = ProjectEnvironment {
        project_directory: project_directory.path().to_path_buf(),
        interpreter,
    };
    (project_directory, project_environment)
}

fn an_installed_module_declaring(
    node_type: &NodeClassImportPath,
    distribution: &str,
) -> serde_json::Value {
    serde_json::json!({
        "import_path": node_type.as_str(),
        "entry_point": "Blur",
        "distribution": distribution,
        "distribution_version": "1.2.3",
    })
}

/// An installed distribution's `tatolab.nodes` classes reach the project's
/// catalog at load, before a graph names one, each under the distribution
/// declaring it; the graph's own types stay out of the installed section.
#[test]
#[serial]
fn a_load_lists_the_node_types_installed_modules_declare_before_a_graph_names_one() {
    let rust_type = a_rust_type_registered_as("BesideAnInstalledModule");
    let installed_type = import_path("tatolab_blur.nodes:Blur");
    let (_project_directory, project_environment) =
        a_project_whose_installed_modules_describe_as(serde_json::json!({
            "described_node_types": [a_described_type(&installed_type, "video")],
            "refused_node_types": [],
            "installed_modules": [an_installed_module_declaring(&installed_type, "tatolab-blur")],
        }));
    let runner = Runner::new().unwrap();
    runner
        .set_node_interpreter_lend_directory(LEND_DIRECTORY_FOR_TEST.into())
        .expect("the runner's first lend directory");

    let loaded_project = runner
        .load_comp_from_graph_snapshot(
            &a_graph_of(&[&rust_type]),
            options_loading_a_comp_of_the_test_project_in(project_environment, "main"),
        )
        .expect("a graph of a Rust type loads beside an installed module");

    let node_types = loaded_project.node_types_this_project_resolves();
    let installed = node_types.node_types_installed_modules_declare();
    assert_eq!(installed.len(), 1);
    let (descriptor, installed_module) = &installed[0];
    assert_eq!(descriptor.node_class_import_path, installed_type);
    assert_eq!(
        installed_module,
        &crate::core::nodes::InstalledModuleOfANodeType {
            distribution: "tatolab-blur".to_string(),
            distribution_version: "1.2.3".to_string(),
            distribution_commit: None,
            distribution_changed_since_its_commit: false,
            distribution_folder: None,
            entry_point: "Blur".to_string(),
        }
    );
    assert_eq!(
        input_port_names_the_comp_resolves_for(&loaded_project, &installed_type),
        ["video"]
    );
    assert!(
        node_types
            .descriptors_described_in_this_projects_node_interpreter_no_installed_module_declares()
            .is_empty()
    );
    assert!(NODE_REGISTRY.descriptor(&installed_type).is_none());
}

/// A recording keeps the packages the nodes placed in the comp come from, as its load read them,
/// and no other installed one.
#[test]
#[serial]
fn a_recording_keeps_the_packages_the_comps_nodes_come_from() {
    let placed = import_path("tatolab_blur.nodes:Blur");
    let not_placed = import_path("tatolab_glow.nodes:Glow");
    let mut blur = an_installed_module_declaring(&placed, "tatolab-blur");
    blur["distribution_commit"] = "0123abcd".into();
    blur["distribution_changed_since_its_commit"] = true.into();
    blur["distribution_folder"] = "/src/tatolab-blur".into();
    let (project_directory, project_environment) =
        a_project_whose_interpreter_describes_every_describe_as(serde_json::json!({
            "described_node_types": [
                a_described_type(&placed, "video"),
                a_described_type(&not_placed, "video"),
            ],
            "refused_node_types": [],
            "installed_modules": [blur, an_installed_module_declaring(&not_placed, "tatolab-glow")],
        }));
    let runner = Runner::new().unwrap();
    runner
        .set_node_interpreter_lend_directory(LEND_DIRECTORY_FOR_TEST.into())
        .expect("the runner's first lend directory");
    runner
        .set_performance_recordings_directory(
            project_directory.path().join("recordings"),
            Err("no trace processor".to_owned()),
        )
        .expect("the runner's recordings directory");
    let loaded_project = runner
        .load_comp_from_graph_snapshot(
            &a_graph_of(&[&placed]),
            options_loading_a_comp_of_the_test_project_in(project_environment, "main"),
        )
        .expect("a graph of an installed module's type loads");

    runner
        .start_recording(
            loaded_project.project_id(),
            Some(5),
            crate::core::performance_recording::GraphicsWorkToCount::Nothing,
        )
        .expect("the comp is recorded");

    let recorded = runner
        .saved_performance_recordings()
        .and_then(|saved| saved.list())
        .expect("the recordings are listed");

    assert_eq!(
        serde_json::to_value(&recorded.recordings[0].packages).unwrap(),
        serde_json::json!([{
            "name": "tatolab-blur",
            "version": "1.2.3",
            "commit": "0123abcd",
            "changed_since_its_commit": true,
            "folder": "/src/tatolab-blur",
        }])
    );
}

/// A class of the project's own code reaches the comp's catalog at load, before a graph
/// names one, as a type its interpreter described and no installed module declares; one it
/// refused is left out and the load stands.
///
/// Mental-revert: the launch describe reads only `installed_modules`, so the project's class is
/// described only once a graph names it, and the catalog holds no descriptor of it at load.
#[test]
#[serial]
fn a_load_lists_the_node_types_the_projects_own_code_declares_before_a_graph_names_one() {
    let rust_type = a_rust_type_registered_as("BesideTheProjectsOwnCode");
    let project_type = import_path("nodes.meter:Thermometer");
    let refused_type = import_path("nodes.broken:Broken");
    let (_project_directory, project_environment) =
        a_project_whose_installed_modules_describe_as(serde_json::json!({
            "described_node_types": [a_described_type(&project_type, "reading")],
            "refused_node_types": [{
                "import_path": refused_type.as_str(),
                "refusal": "its module `nodes.broken` did not import",
            }],
            "installed_modules": [],
            "project_node_types": [project_type.as_str(), refused_type.as_str()],
        }));
    let runner = Runner::new().unwrap();
    runner
        .set_node_interpreter_lend_directory(LEND_DIRECTORY_FOR_TEST.into())
        .expect("the runner's first lend directory");

    let loaded_project = runner
        .load_comp_from_graph_snapshot(
            &a_graph_of(&[&rust_type]),
            options_loading_a_comp_of_the_test_project_in(project_environment, "main"),
        )
        .expect("a graph of a Rust type loads beside the project's own code");

    let node_types = loaded_project.node_types_this_project_resolves();
    assert!(node_types.node_types_installed_modules_declare().is_empty());
    assert_eq!(
        node_types
            .descriptors_described_in_this_projects_node_interpreter_no_installed_module_declares()
            .into_iter()
            .map(|descriptor| descriptor.node_class_import_path)
            .collect::<Vec<_>>(),
        std::slice::from_ref(&project_type)
    );
    assert_eq!(
        input_port_names_the_comp_resolves_for(&loaded_project, &project_type),
        ["reading"]
    );
    assert!(node_types.descriptor(&refused_type).is_none());
    assert!(NODE_REGISTRY.descriptor(&project_type).is_none());
}

/// An installed module that cannot be described, or an installed-modules
/// describe that prints nothing, never fails a load no graph node needs it for.
#[test]
#[serial]
fn an_installed_module_that_cannot_be_described_leaves_the_load_standing() {
    let rust_type = a_rust_type_registered_as("BesideARefusedInstalledModule");
    let refused_type = import_path("tatolab_broken.nodes:Broken");
    let (_refusing_project, refusing_environment) =
        a_project_whose_installed_modules_describe_as(serde_json::json!({
            "described_node_types": [],
            "refused_node_types": [{
                "import_path": refused_type.as_str(),
                "refusal": "its module `tatolab_broken.nodes` did not import",
            }],
            "installed_modules": [an_installed_module_declaring(&refused_type, "tatolab-broken")],
        }));
    let (_silent_project, silent_environment) =
        a_project_whose_installed_modules_describe_as(serde_json::json!(null));
    let runner = Runner::new().unwrap();
    runner
        .set_node_interpreter_lend_directory(LEND_DIRECTORY_FOR_TEST.into())
        .expect("the runner's first lend directory");

    for (project_id, project_environment) in [
        ("refusing", refusing_environment),
        ("silent", silent_environment),
    ] {
        let loaded_project = runner
            .load_comp_from_graph_snapshot(
                &a_graph_of(&[&rust_type]),
                options_loading_a_comp_of_the_test_project_in(project_environment, project_id),
            )
            .expect("the load stands without the installed module");
        assert!(
            loaded_project
                .node_types_this_project_resolves()
                .node_types_installed_modules_declare()
                .is_empty()
        );
        assert!(
            loaded_project
                .node_types_this_project_resolves()
                .descriptor(&refused_type)
                .is_none()
        );
    }
}

/// A conversion an installed module declares, Texture to Texture, as its describe states it.
fn a_described_conversion(node_type: &NodeClassImportPath) -> serde_json::Value {
    let picture = |name: &str| {
        serde_json::json!({
            "name": name, "description": "", "pin_declaration": {"pin_type": {"kind": "is", "pin_type": {"type": "texture"}}, "flow": "stream"},
            "delivery_profile": "newest",
        })
    };
    serde_json::json!({
        "import_path": node_type.as_str(),
        "short_name": "Sharpen",
        "description": "sharpens",
        "kind": "process",
        "execution": {"mode": "reactive"},
        "scheduling_priority": null,
        "paced_by_real_time": false,
        "input_ports": [picture("video")],
        "output_ports": [picture("out")],
        "conversion": true,
    })
}

/// A conversion an installed module's describe states is registered and offered to the
/// comp's verdict when the loaded graph names the type, which the load describes again.
///
/// Mental-revert: registering the installed module's type as a project's refuses it as one
/// stating a conversion, and so does describing the graph's types before the installed
/// modules'; either way the load is refused.
#[test]
#[serial]
fn a_conversion_an_installed_module_declares_is_offered_when_a_loaded_graph_names_it() {
    let installed_type = import_path("tatolab_sharpen.nodes:Sharpen");
    let document = serde_json::json!({
        "described_node_types": [a_described_conversion(&installed_type)],
        "refused_node_types": [],
        "installed_modules": [an_installed_module_declaring(&installed_type, "tatolab-sharpen")],
    });
    let (_project_directory, project_environment) =
        a_project_whose_interpreter_describes_every_describe_as(document);
    let runner = Runner::new().unwrap();
    runner
        .set_node_interpreter_lend_directory(LEND_DIRECTORY_FOR_TEST.into())
        .expect("the runner's first lend directory");

    let loaded_project = runner
        .load_comp_from_graph_snapshot(
            &a_graph_of(&[&installed_type]),
            options_loading_a_comp_of_the_test_project_in(project_environment, "main"),
        )
        .expect("a graph naming an installed module's conversion loads");

    assert!(
        loaded_project
            .node_types_this_project_resolves()
            .pin_conversions()
            .iter()
            .any(|conversion| conversion.node_type == installed_type),
        "the installed module's conversion is offered"
    );
}

/// A project directory holding a stand-in interpreter that answers every describe, of the
/// installed modules or of the types a graph names, with `describe_document`.
fn a_project_whose_interpreter_describes_every_describe_as(
    describe_document: serde_json::Value,
) -> (tempfile::TempDir, ProjectEnvironment) {
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let interpreter = project_directory.path().join("stub-python");
    crate::core::test_support::write_an_executable_script_from_a_child_process(
        &interpreter,
        &format!("#!/bin/sh\ncat <<'DESCRIBED'\n{describe_document}\nDESCRIBED\n"),
    );
    let project_environment = ProjectEnvironment {
        project_directory: project_directory.path().to_path_buf(),
        interpreter,
    };
    (project_directory, project_environment)
}
