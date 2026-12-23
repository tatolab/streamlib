// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::Path;

use super::*;
use crate::stress_benchmark::pacing::StressPacing;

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
        "tatolab.compositor.alpha_over_compositor:AlphaOverCompositor",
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
            "tatolab-testpattern",
            "tatolab-compositor"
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
    let stress_projects =
        super::super::every_stress_project(&repository_root).expect("the stress projects");
    assert!(
        !stress_projects.is_empty(),
        "the stress projects' comps are read"
    );
    for stress_project in stress_projects {
        let comp: serde_json::Value = serde_json::from_slice(
            &std::fs::read(stress_comp_path(&repository_root, &stress_project)).unwrap(),
        )
        .unwrap();
        let asset = comp["asset"]
            .as_str()
            .and_then(|asset| Uuid::parse_str(asset).ok())
            .unwrap_or_else(|| panic!("{stress_project}'s comp carries an asset UUID"));
        assert_ne!(
            asset,
            project_uuid_of(&stress_project),
            "{stress_project} carries the asset id of the project it is staged as"
        );
    }
}

#[test]
fn every_stress_project_stages_with_its_scene_renders_counted() {
    let repository_root = crate::workspace_root().expect("the repository root");
    let scratch = tempfile::tempdir().unwrap();
    for (stress_project, scene_renders) in [("virtual-set-1080p", 1), ("two-scene-renders", 2)] {
        let project = scratch.path().join(stress_project);
        let staged = stage_the_stress_project(
            &StressSources::of_one_checkout(&repository_root),
            stress_project,
            &project,
            &scratch.path().join("builds"),
            StressPacing::Paced,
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

/// Mental-revert: staged without the folder, the runtime finds no `nodes.mask_at_15_hertz` to
/// import, and the project never draws.
#[test]
fn a_stress_project_placing_a_node_of_the_stress_projects_is_staged_with_their_nodes() {
    let repository_root = crate::workspace_root().expect("the repository root");
    let scratch = tempfile::tempdir().unwrap();
    for (stress_project, holds_their_nodes) in [
        ("virtual-set-graded-and-composited", true),
        ("virtual-set-1080p", false),
    ] {
        let project = scratch.path().join(stress_project);
        stage_the_stress_project(
            &StressSources::of_one_checkout(&repository_root),
            stress_project,
            &project,
            &scratch.path().join("builds"),
            StressPacing::Paced,
        )
        .unwrap();
        assert_eq!(
            project.join("nodes/mask_at_15_hertz.py").is_file(),
            holds_their_nodes,
            "{stress_project}"
        );
    }
}

#[test]
fn every_package_taken_from_the_checkout_builds_into_one_target_directory() {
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
    assert_eq!(target_directories, ["/builds"; 3]);
}

#[test]
fn the_packages_build_under_the_cargo_target_directory_or_else_the_checkout_s() {
    assert_eq!(
        package_build_root(
            Path::new("/checkout"),
            Some("/shared-target".into()),
            Path::new("/checkout")
        ),
        Path::new("/shared-target/stress-benchmark-package-builds")
    );
    assert_eq!(
        package_build_root(Path::new("/checkout"), None, Path::new("/checkout")),
        Path::new("/checkout/target/stress-benchmark-package-builds")
    );
}

/// Cargo reads a relative `CARGO_TARGET_DIR` from the directory it runs in; a package's build
/// runs in the package's folder, so the benchmark resolves it first.
///
/// Mental-revert: passed on relative, `target/custom` lands under each package's own folder.
#[test]
fn a_relative_cargo_target_directory_is_resolved_against_the_directory_the_benchmark_runs_in() {
    assert_eq!(
        package_build_root(
            Path::new("/checkout"),
            Some("target/custom".into()),
            Path::new("/checkout/xtask")
        ),
        Path::new("/checkout/xtask/target/custom/stress-benchmark-package-builds")
    );
    assert_eq!(
        package_build_root(
            Path::new("/checkout"),
            Some("/shared-target".into()),
            Path::new("/elsewhere")
        ),
        Path::new("/shared-target/stress-benchmark-package-builds")
    );
}

/// Mental-revert: staged with no clock, an unpaced run draws at Scene Render's interval.
#[test]
fn an_unpaced_stress_project_is_staged_on_the_pacing_s_stepped_clock() {
    let repository_root = crate::workspace_root().expect("the repository root");
    let scratch = tempfile::tempdir().unwrap();
    for pacing in [StressPacing::Paced, StressPacing::Unpaced] {
        let project = scratch.path().join(format!("{pacing:?}"));
        stage_the_stress_project(
            &StressSources::of_one_checkout(&repository_root),
            "virtual-set-1080p",
            &project,
            &scratch.path().join("builds"),
            pacing,
        )
        .unwrap();
        let project_file: TatolabProjectFile =
            serde_json::from_slice(&std::fs::read(project.join(PROJECT_FILE_NAME)).unwrap())
                .unwrap();
        assert_eq!(project_file.clock, pacing.clock(), "{pacing:?}");
    }
}

/// A run of an older checkout measures its packages, scene and runtime with this checkout's
/// stress projects, so a stress project added since runs on it too.
///
/// Mental-revert: staged from one root, the older checkout's missing comp refuses the run.
#[test]
fn a_stress_project_of_this_checkout_stages_with_another_checkout_s_scene_and_packages() {
    let repository_root = crate::workspace_root().expect("the repository root");
    let scratch = tempfile::tempdir().unwrap();
    let measured_checkout = scratch.path().join("older");
    std::fs::create_dir_all(measured_checkout.join(VIRTUAL_SET_SCENES)).unwrap();
    copy_the_folder(
        &repository_root.join(VIRTUAL_SET_SCENES),
        &measured_checkout.join(VIRTUAL_SET_SCENES),
    )
    .unwrap();
    let sources = StressSources {
        stress_projects_checkout: repository_root.clone(),
        measured_checkout: measured_checkout.clone(),
    };
    let project = scratch.path().join("project");
    stage_the_stress_project(
        &sources,
        "virtual-set-1080p",
        &project,
        &scratch.path().join("builds"),
        StressPacing::Paced,
    )
    .unwrap();
    assert_eq!(
        std::fs::read(project.join("comps/main.comp.json")).unwrap(),
        std::fs::read(stress_comp_path(&repository_root, "virtual-set-1080p")).unwrap()
    );
    let pyproject: toml::Table = std::fs::read_to_string(project.join("pyproject.toml"))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        pyproject["tool"]["uv"]["sources"]["tatolab-scene"]["path"].as_str(),
        Some(
            measured_checkout
                .join("packages/tatolab-scene")
                .display()
                .to_string()
                .as_str()
        )
    );
}
