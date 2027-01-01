// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stress project staged as a project the runtime opens: its comp document, the virtual set's
//! scene and props as the project's assets, the stress projects' own nodes where it places any,
//! and a pyproject taking the packages its other nodes come from out of this checkout.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use streamlib_project_repository::{
    ASSET_SIDECAR_FILE_SUFFIX, PROJECT_FILE_NAME, ProjectAssetKind, ProjectAssetSidecar,
    TatolabProjectFile, canonical_project_json_bytes, content_sha256_of,
};
use uuid::{Uuid, uuid};

use super::STRESS_PROJECTS_DIRECTORY;
use super::pacing::StressPacing;

/// The virtual set's scene folder, whose scene and sidecar the stress projects' graphs name.
const VIRTUAL_SET_SCENES: &str = "examples/virtual-set/scenes";

/// The prop an instanced stress project copies, and the asset UUID its graph names it by.
const INSTANCED_SHAPE: &str = "props/ceramic_vase_02/ceramic_vase_02.usda";
const INSTANCED_SHAPE_ASSET: Uuid = uuid!("9b3e6c21-4f7a-4d58-8e2b-1c6d0a9f3e74");

/// The folder of the stress projects' own nodes, beside their comp documents, and the module path
/// their types start with once it is staged in a project.
const NODES_OF_THE_STRESS_PROJECTS: &str = "nodes";

/// The namespace a staged project's UUID is formed in from its stress project's name.
const STRESS_PROJECT_NAMESPACE: Uuid = uuid!("6d0a4b2e-1f3c-4e8a-9b7d-2c5e8f1a3d60");

/// A distribution a stress project's nodes come from.
struct NodeDistribution {
    /// The module path its node types start with, up to the `:` or a `.` of a submodule.
    module: &'static str,
    name: &'static str,
    /// Its folder in this checkout.
    folder: &'static str,
}

const NODE_DISTRIBUTIONS: &[NodeDistribution] = &[
    NodeDistribution {
        module: "tatolab.scene",
        name: "tatolab-scene",
        folder: "packages/tatolab-scene",
    },
    NodeDistribution {
        module: "tatolab.ai",
        name: "tatolab-ai",
        folder: "packages/tatolab-ai",
    },
    NodeDistribution {
        module: "tatolab.testpattern",
        name: "tatolab-testpattern",
        folder: "packages/tatolab-testpattern",
    },
    NodeDistribution {
        module: "tatolab.compositor",
        name: "tatolab-compositor",
        folder: "packages/tatolab-compositor",
    },
];

/// Where a staged stress project's parts come from: its comp document from one checkout, and the
/// scene, packages and SDK it measures from another, which is the same one unless an older
/// checkout is measured with this one's stress projects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StressSources {
    /// The checkout whose `tests/project-on-runtime/stress-projects` holds the comp documents and
    /// the stress projects' own nodes.
    pub stress_projects_checkout: PathBuf,
    /// The checkout whose virtual set scene, node packages and SDK are measured.
    pub measured_checkout: PathBuf,
}

impl StressSources {
    /// Every part from `checkout`.
    pub fn of_one_checkout(checkout: &Path) -> Self {
        Self {
            stress_projects_checkout: checkout.to_owned(),
            measured_checkout: checkout.to_owned(),
        }
    }
}

/// What the staged project holds that the run waits on.
pub struct StagedStressProject {
    /// How many Scene Render nodes the project draws with.
    pub scene_render_count: usize,
}

/// What the node type of every Scene Render ends in.
pub(super) const SCENE_RENDER_NODE_TYPE_ENDS: &str = ":SceneRender";

/// The folder under the cargo target directory each package the stress projects take from the
/// checkout is built in, one target directory for them all.
const PACKAGE_BUILDS_FOLDER: &str = "stress-benchmark-package-builds";

/// Where each package a stress project takes from the checkout builds its compiled library:
/// under `cargo_target_directory`, the `CARGO_TARGET_DIR` set, read from `working_directory` as
/// cargo reads it when relative, or else the checkout's `target`.
pub fn package_build_root(
    repository_root: &Path,
    cargo_target_directory: Option<std::ffi::OsString>,
    working_directory: &Path,
) -> PathBuf {
    cargo_target_directory
        .map_or_else(
            || repository_root.join("target"),
            |target| working_directory.join(target),
        )
        .join(PACKAGE_BUILDS_FOLDER)
}

/// The comp document of `stress_project` in the checkout at `repository_root`.
pub fn stress_comp_path(repository_root: &Path, stress_project: &str) -> PathBuf {
    repository_root
        .join(STRESS_PROJECTS_DIRECTORY)
        .join(format!("{stress_project}.comp.json"))
}

/// Stage `stress_project`'s comp document as the project at `project` from `sources`, on the
/// clock `pacing` runs on, its packages built under `package_builds`.
pub fn stage_the_stress_project(
    sources: &StressSources,
    stress_project: &str,
    project: &Path,
    package_builds: &Path,
    pacing: StressPacing,
) -> Result<StagedStressProject> {
    let measured_checkout = &sources.measured_checkout;
    let graph_path = stress_comp_path(&sources.stress_projects_checkout, stress_project);
    let graph_text = std::fs::read_to_string(&graph_path)
        .with_context(|| format!("no stress project at {}", graph_path.display()))?;
    let graph: serde_json::Value = serde_json::from_str(&graph_text)?;
    let node_types: Vec<&str> = graph["nodes"]
        .as_array()
        .context("the comp document lists no nodes")?
        .iter()
        .filter_map(|node| node["type"].as_str())
        .collect();

    std::fs::create_dir_all(project.join("comps"))?;
    std::fs::write(project.join("comps/main.comp.json"), &graph_text)?;
    copy_the_folder(
        &measured_checkout.join(VIRTUAL_SET_SCENES),
        &project.join("scenes"),
    )?;
    write_a_scene_asset_sidecar(
        &project.join("scenes").join(INSTANCED_SHAPE),
        INSTANCED_SHAPE_ASSET,
    )?;
    if node_types
        .iter()
        .any(|node_type| is_a_node_of(node_type, NODES_OF_THE_STRESS_PROJECTS))
    {
        copy_the_folder(
            &sources
                .stress_projects_checkout
                .join(STRESS_PROJECTS_DIRECTORY)
                .join(NODES_OF_THE_STRESS_PROJECTS),
            &project.join(NODES_OF_THE_STRESS_PROJECTS),
        )?;
    }
    let project_file = TatolabProjectFile {
        project: project_uuid_of(stress_project),
        name: format!("Stress: {stress_project}"),
        description: Some(format!(
            "The stress project {stress_project}, staged by cargo xtask stress-benchmark."
        )),
        cover: None,
        created_with_runtime: None,
        dependencies: Vec::new(),
        node_type_groups: BTreeMap::new(),
        ocio: None,
        clock: pacing.clock(),
        graphics_frames_in_flight: None,
        external_control_bindings: Vec::new(),
    };
    std::fs::write(
        project.join(PROJECT_FILE_NAME),
        canonical_project_json_bytes(&project_file)?,
    )?;
    std::fs::write(project.join(".python-version"), "3.12\n")?;
    std::fs::write(
        project.join("pyproject.toml"),
        pyproject_for(
            measured_checkout,
            stress_project,
            &node_types,
            package_builds,
        )?,
    )?;
    Ok(StagedStressProject {
        scene_render_count: node_types
            .iter()
            .filter(|node_type| node_type.ends_with(SCENE_RENDER_NODE_TYPE_ENDS))
            .count(),
    })
}

/// Whether `node_type`, as `module.path:Name`, is a node of `module` or of a submodule of it.
fn is_a_node_of(node_type: &str, module: &str) -> bool {
    let node_module = node_type.split(':').next().unwrap_or_default();
    node_module == module
        || node_module
            .strip_prefix(module)
            .is_some_and(|rest| rest.starts_with('.'))
}

/// The pyproject of a stress project whose nodes have `node_types`: `tatolab-sdk` and each
/// distribution a node comes from, taken from this checkout. Core Nodes is none of them: the
/// runtime unit carries it, and links it into every project it opens.
pub fn pyproject_for(
    repository_root: &Path,
    stress_project: &str,
    node_types: &[&str],
    package_builds: &Path,
) -> Result<String> {
    let path_of = |folder: &str| repository_root.join(folder).display().to_string();
    let mut dependencies = vec!["tatolab-sdk".to_owned()];
    let mut sources = toml::Table::new();
    sources.insert(
        "tatolab-sdk".to_owned(),
        toml::Value::Table(toml::toml! {
            path = (path_of("sdk/tatolab-sdk"))
            editable = true
        }),
    );
    for distribution in NODE_DISTRIBUTIONS {
        if node_types
            .iter()
            .any(|node_type| is_a_node_of(node_type, distribution.module))
        {
            dependencies.push(distribution.name.to_owned());
            sources.insert(
                distribution.name.to_owned(),
                toml::Value::Table(toml::toml! { path = (path_of(distribution.folder)) }),
            );
        }
    }
    // uv rebuilds a directory source only when its `pyproject.toml` changes, so a package's
    // Python changed since the last stage would run as it was built then: each is reinstalled
    // at every sync.
    let reinstalled = dependencies.clone();
    // Each package's compiled library has a name of its own (`check-native-library-names`), so
    // one target directory builds them all.
    let target_directory = package_builds.display().to_string();
    let build_variables: toml::Table = dependencies
        .iter()
        .map(|distribution| {
            (
                distribution.clone(),
                toml::Value::Table(toml::toml! { CARGO_TARGET_DIR = (target_directory.as_str()) }),
            )
        })
        .collect();
    let pyproject = toml::toml! {
        [project]
        name = (format!("stress-{stress_project}"))
        version = "0.1.0"
        requires-python = ">=3.12"
        dependencies = (dependencies)

        [tool.uv]
        sources = (sources)
        reinstall-package = (reinstalled)
        extra-build-variables = (build_variables)
    };
    Ok(toml::to_string(&pyproject)?)
}

/// The UUID of `stress_project`'s staged project: the same on every run, and differing by stress project.
pub fn project_uuid_of(stress_project: &str) -> Uuid {
    Uuid::new_v5(&STRESS_PROJECT_NAMESPACE, stress_project.as_bytes())
}

fn copy_the_folder(from: &Path, to: &Path) -> Result<()> {
    for entry in walkdir::WalkDir::new(from) {
        let entry = entry?;
        let destination = to.join(entry.path().strip_prefix(from)?);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&destination)?;
        } else {
            std::fs::copy(entry.path(), &destination)?;
        }
    }
    Ok(())
}

/// The sidecar the runtime finds `file` by as the project's scene asset `asset`.
fn write_a_scene_asset_sidecar(file: &Path, asset: Uuid) -> Result<()> {
    let content = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let sidecar = ProjectAssetSidecar {
        asset,
        kind: ProjectAssetKind::Scene,
        content_sha256: content_sha256_of(&content),
        content_byte_len: content.len() as u64,
        import_settings: Default::default(),
    };
    let mut sidecar_path = file.as_os_str().to_owned();
    sidecar_path.push(ASSET_SIDECAR_FILE_SUFFIX);
    std::fs::write(sidecar_path, canonical_project_json_bytes(&sidecar)?)?;
    Ok(())
}

#[cfg(test)]
mod tests;
