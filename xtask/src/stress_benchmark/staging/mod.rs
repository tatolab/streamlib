// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stress stream staged as a project the runtime opens: its graph document, the virtual set's
//! scene and props as the project's assets, and a pyproject taking the nodes it names from this
//! checkout.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use streamlib_project_repository::{
    ASSET_SIDECAR_FILE_SUFFIX, PROJECT_FILE_NAME, ProjectAssetKind, ProjectAssetSidecar,
    TatolabProjectFile, canonical_project_json_bytes, content_sha256_of,
};
use uuid::{Uuid, uuid};

use super::STRESS_STREAMS_DIRECTORY;

/// The virtual set's scene folder, whose scene and sidecar the stress streams' graphs name.
const VIRTUAL_SET_SCENES: &str = "examples/virtual-set/scenes";

/// The prop an instanced stress stream copies, and the asset UUID its graph names it by.
const INSTANCED_SHAPE: &str = "props/ceramic_vase_02/ceramic_vase_02.usda";
const INSTANCED_SHAPE_ASSET: Uuid = uuid!("9b3e6c21-4f7a-4d58-8e2b-1c6d0a9f3e74");

/// The namespace a staged project's UUID is formed in from its stream's name.
const STRESS_STREAM_PROJECT_NAMESPACE: Uuid = uuid!("6d0a4b2e-1f3c-4e8a-9b7d-2c5e8f1a3d60");

/// A distribution a stress stream's nodes come from.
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
];

/// What the staged project holds that the run waits on.
pub struct StagedStressStream {
    /// How many Scene Render nodes the stream draws with.
    pub scene_render_count: usize,
}

/// Stage `stream`'s graph document as the project at `project`.
pub fn stage_the_stress_stream_project(
    repository_root: &Path,
    stream: &str,
    project: &Path,
) -> Result<StagedStressStream> {
    let graph_path = repository_root
        .join(STRESS_STREAMS_DIRECTORY)
        .join(format!("{stream}.graph.json"));
    let graph_text = std::fs::read_to_string(&graph_path)
        .with_context(|| format!("no stress stream at {}", graph_path.display()))?;
    let graph: serde_json::Value = serde_json::from_str(&graph_text)?;
    let node_types: Vec<&str> = graph["nodes"]
        .as_array()
        .context("the graph document lists no nodes")?
        .iter()
        .filter_map(|node| node["type"].as_str())
        .collect();

    std::fs::create_dir_all(project.join("streams"))?;
    std::fs::write(project.join("streams/main.graph.json"), &graph_text)?;
    copy_the_folder(
        &repository_root.join(VIRTUAL_SET_SCENES),
        &project.join("scenes"),
    )?;
    write_a_scene_asset_sidecar(
        &project.join("scenes").join(INSTANCED_SHAPE),
        INSTANCED_SHAPE_ASSET,
    )?;
    let project_file = TatolabProjectFile {
        project: project_uuid_of(stream),
        name: format!("Stress: {stream}"),
        description: Some(format!(
            "The stress stream {stream}, staged by cargo xtask stress-benchmark."
        )),
        cover: None,
        created_with_runtime: None,
        dependencies: Vec::new(),
        node_type_groups: BTreeMap::new(),
        ocio: None,
    };
    std::fs::write(
        project.join(PROJECT_FILE_NAME),
        canonical_project_json_bytes(&project_file)?,
    )?;
    std::fs::write(project.join(".python-version"), "3.12\n")?;
    std::fs::write(
        project.join("pyproject.toml"),
        pyproject_for(repository_root, stream, &node_types)?,
    )?;
    Ok(StagedStressStream {
        scene_render_count: node_types
            .iter()
            .filter(|node_type| node_type.ends_with(":SceneRender"))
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

/// The pyproject of a stress stream whose nodes have `node_types`: `tatolab-stream` and each
/// distribution a node comes from, taken from this checkout.
pub fn pyproject_for(repository_root: &Path, stream: &str, node_types: &[&str]) -> Result<String> {
    let path_of = |folder: &str| repository_root.join(folder).display().to_string();
    let mut dependencies = vec!["tatolab-stream".to_owned()];
    let mut sources = toml::Table::new();
    sources.insert(
        "tatolab-stream".to_owned(),
        toml::Value::Table(toml::toml! {
            path = (path_of("sdk/tatolab-stream"))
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
    let pyproject = toml::toml! {
        [project]
        name = (format!("stress-{stream}"))
        version = "0.1.0"
        requires-python = ">=3.12"
        dependencies = (dependencies)

        [tool.uv]
        sources = (sources)
        reinstall-package = (reinstalled)
    };
    Ok(toml::to_string(&pyproject)?)
}

/// The UUID of `stream`'s staged project: the same on every run, and differing by stream.
pub fn project_uuid_of(stream: &str) -> Uuid {
    Uuid::new_v5(&STRESS_STREAM_PROJECT_NAMESPACE, stream.as_bytes())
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
