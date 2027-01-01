// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::performance_recording::GraphicsWorkToCount;

/// The packages a recording of the loaded comp of `node_type` keeps, as JSON.
fn the_packages_a_recording_keeps(
    project_environment: ProjectEnvironment,
    node_type: &NodeClassImportPath,
) -> serde_json::Value {
    let runner = Runner::new().unwrap();
    runner
        .set_node_interpreter_lend_directory(LEND_DIRECTORY_FOR_TEST.into())
        .expect("the runner's first lend directory");
    runner
        .set_performance_recordings_directory(
            project_environment.project_directory.join("recordings"),
            Err("no trace processor".to_owned()),
        )
        .expect("the runner's recordings directory");
    let loaded_project = runner
        .load_comp_from_graph_snapshot(
            &a_graph_of(&[node_type]),
            options_loading_a_comp_of_the_test_project_in(project_environment, "main"),
        )
        .expect("the graph loads");
    runner
        .start_recording(
            loaded_project.project_id(),
            Some(5),
            GraphicsWorkToCount::default(),
        )
        .expect("the comp is recorded");
    let recorded = runner
        .saved_performance_recordings()
        .and_then(|saved| saved.list())
        .expect("the recordings are listed");
    serde_json::to_value(&recorded.recordings[0].packages).unwrap()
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
    let (_project_directory, project_environment) =
        a_project_whose_interpreter_describes_every_describe_as(serde_json::json!({
            "described_node_types": [
                a_described_type(&placed, "video"),
                a_described_type(&not_placed, "video"),
            ],
            "refused_node_types": [],
            "installed_modules": [blur, an_installed_module_declaring(&not_placed, "tatolab-glow")],
        }));

    assert_eq!(
        the_packages_a_recording_keeps(project_environment, &placed),
        serde_json::json!([{
            "name": "tatolab-blur",
            "version": "1.2.3",
            "commit": "0123abcd",
            "changed_since_its_commit": true,
            "folder": "/src/tatolab-blur",
        }])
    );
}

#[test]
#[serial]
fn a_recording_of_a_comp_whose_installed_modules_could_not_be_read_says_it_knows_no_packages() {
    let rust_type = a_rust_type_registered_as("BesideModulesNotRead");
    let (_project_directory, project_environment) =
        a_project_whose_interpreter_describes_every_describe_as("no document".into());

    assert!(the_packages_a_recording_keeps(project_environment, &rust_type).is_null());
}
