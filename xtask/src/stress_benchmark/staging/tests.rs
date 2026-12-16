// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::Path;

use super::*;

fn pyproject_of(node_types: &[&str]) -> toml::Table {
    pyproject_for(
        Path::new("/checkout"),
        "a-stress",
        node_types,
        Path::new("/builds"),
    )
    .unwrap()
    .parse()
    .unwrap()
}

#[test]
fn a_stress_project_s_pyproject_takes_each_distribution_its_nodes_name_from_the_checkout() {
    let pyproject = pyproject_of(&[
        "tatolab.scene:Scene",
        "tatolab.scene.scene_render:SceneRender",
        "tatolab.testpattern:TestPatternSource",
        "tatolab.ai.estimate_depth:EstimateDepth",
    ]);
    let dependencies: Vec<&str> = pyproject["project"]["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(toml::Value::as_str)
        .collect();
    assert_eq!(
        dependencies,
        [
            "tatolab-sdk",
            "tatolab-scene",
            "tatolab-ai",
            "tatolab-testpattern"
        ]
    );
    let sources = &pyproject["tool"]["uv"]["sources"];
    assert_eq!(
        sources["tatolab-sdk"]["path"].as_str(),
        Some("/checkout/sdk/tatolab-sdk")
    );
    assert_eq!(sources["tatolab-sdk"]["editable"].as_bool(), Some(true));
    assert_eq!(
        sources["tatolab-ai"]["path"].as_str(),
        Some("/checkout/packages/tatolab-ai")
    );
    let reinstalled: Vec<&str> = pyproject["tool"]["uv"]["reinstall-package"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(toml::Value::as_str)
        .collect();
    assert_eq!(
        reinstalled, dependencies,
        "every package taken from the checkout is rebuilt at each sync"
    );
}

#[test]
fn a_stress_project_without_a_model_node_leaves_the_model_distribution_out() {
    let pyproject = pyproject_of(&[
        "tatolab.scene:Scene",
        "tatolab.scene.scene_render:SceneRender",
    ]);
    assert!(
        pyproject["tool"]["uv"]["sources"]
            .get("tatolab-ai")
            .is_none()
    );
}

#[test]
fn a_node_belongs_to_its_module_and_its_submodules_but_not_a_module_sharing_its_prefix() {
    assert!(is_a_node_of("tatolab.scene:Scene", "tatolab.scene"));
    assert!(is_a_node_of(
        "tatolab.scene.scene_render:SceneRender",
        "tatolab.scene"
    ));
    assert!(!is_a_node_of("tatolab.scenery:Hill", "tatolab.scene"));
}

#[test]
fn a_stress_project_s_project_uuid_is_the_same_on_every_run_and_differs_by_stress_project() {
    assert_eq!(project_uuid_of("a"), project_uuid_of("a"));
    assert_ne!(project_uuid_of("a"), project_uuid_of("b"));
}

/// No stress project's comp carries the asset id of the project it is
/// staged as: the project's root comp places its `main` comp by that id, so
/// a comp of the project's own id holds itself as a fragment, a cycle the
/// runtime refuses to load.
#[test]
fn no_stress_comp_carries_the_asset_id_of_the_project_it_is_staged_as() {
    let repository_root = crate::workspace_root().expect("the repository root");
    let mut checked = 0;
    for entry in std::fs::read_dir(repository_root.join(STRESS_PROJECTS_DIRECTORY)).unwrap() {
        let path = entry.unwrap().path();
        let Some(stress_project) = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".comp.json"))
        else {
            continue;
        };
        let comp: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let asset = comp["asset"].as_str().unwrap_or_default();
        assert_ne!(
            Uuid::parse_str(asset).ok(),
            Some(project_uuid_of(stress_project)),
            "{stress_project} carries the asset id of the project it is staged as"
        );
        checked += 1;
    }
    assert!(checked > 0, "the stress projects' comps are read");
}

#[test]
fn every_stress_project_stages_with_its_scene_renders_counted() {
    let repository_root = crate::workspace_root().expect("the repository root");
    let scratch = tempfile::tempdir().unwrap();
    for (stress_project, scene_renders) in [("virtual-set-1080p", 1), ("two-scene-renders", 2)] {
        let project = scratch.path().join(stress_project);
        let staged = stage_the_stress_project(
            &repository_root,
            stress_project,
            &project,
            &scratch.path().join("builds"),
        )
        .unwrap();
        assert_eq!(staged.scene_render_count, scene_renders, "{stress_project}");
        assert!(project.join("comps/main.comp.json").is_file());
        let project_file: TatolabProjectFile =
            serde_json::from_slice(&std::fs::read(project.join(PROJECT_FILE_NAME)).unwrap())
                .unwrap();
        assert_eq!(project_file.project, project_uuid_of(stress_project));
        let sidecar: ProjectAssetSidecar = serde_json::from_slice(
            &std::fs::read(
                project.join("scenes/props/ceramic_vase_02/ceramic_vase_02.usda.asset.json"),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(sidecar.asset, INSTANCED_SHAPE_ASSET);
    }
}

/// Several packages name their compiled library `_native`; built into one target directory, a
/// package's build can take another's library that cargo counts as fresh.
#[test]
fn each_package_taken_from_the_checkout_builds_into_a_target_directory_of_its_own() {
    let pyproject = pyproject_of(&[
        "tatolab.scene:Scene",
        "tatolab.scene.scene_render:SceneRender",
        "tatolab.ai.estimate_depth:EstimateDepth",
    ]);
    let build_variables = &pyproject["tool"]["uv"]["extra-build-variables"];
    let target_directory_of = |distribution: &str| {
        build_variables[distribution]["CARGO_TARGET_DIR"]
            .as_str()
            .unwrap_or_else(|| panic!("{distribution} has no target directory: {pyproject}"))
            .to_owned()
    };
    let target_directories: Vec<String> = ["tatolab-sdk", "tatolab-scene", "tatolab-ai"]
        .into_iter()
        .map(target_directory_of)
        .collect();
    assert_eq!(
        target_directories,
        [
            "/builds/tatolab-sdk",
            "/builds/tatolab-scene",
            "/builds/tatolab-ai"
        ]
    );
}

#[test]
fn the_packages_build_under_the_cargo_target_directory_or_else_the_checkout_s() {
    assert_eq!(
        package_build_root(Path::new("/checkout"), Some("/shared-target".into())),
        Path::new("/shared-target/stress-benchmark-package-builds")
    );
    assert_eq!(
        package_build_root(Path::new("/checkout"), None),
        Path::new("/checkout/target/stress-benchmark-package-builds")
    );
}
