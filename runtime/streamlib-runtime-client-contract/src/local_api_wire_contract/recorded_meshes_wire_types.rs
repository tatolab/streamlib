// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// What the graphics card counted of one mesh in one pass of a node, every time the pass ran while
/// the recording was made added up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct TotalOfARecordedMesh {
    /// The mesh, by the name its node calls it; absent for what a pass drew that its node named no
    /// mesh of, all together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<String>,
    /// The pass that drew it.
    pub pass: String,
    /// The node whose pass that is, by its path of names.
    pub node: String,
    /// Its UUID; absent for a node that had none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    /// How many times the pass ran and was counted.
    pub counted_in_passes: u64,
    /// How many instances of it the pass drew, at the most.
    pub instances: u64,
    /// How many triangles were drawn of it in all.
    pub triangles: u64,
    /// How many of them were left once those outside the picture were dropped and those across its
    /// edge cut, which may make more than one of one.
    pub triangles_after_clipping: u64,
    /// How many times the pixel shader ran for it in all.
    pub pixel_shader_runs: u64,
}

/// The `total_recorded_meshes` operation's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
pub struct TotalRecordedMeshesToolResult {
    /// Those drawn with the most triangles for each run of the pixel shader first, the passes in
    /// which it ran for nothing at all last.
    pub meshes: Vec<TotalOfARecordedMesh>,
    /// Whether there are more than were asked for.
    pub more: bool,
}
