// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// What a pass on the graphics card was given and what the card counted in it. `bytes_uploaded` and
/// those `for_rays` are in every recording, the others only in one that counts the card's work.
/// Each is absent where it does not apply: a pass that draws has no workgroups, and one that
/// computes no triangles.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "json-schema", derive(schemars::JsonSchema))]
#[serde(default)]
pub struct WorkOfAGraphicsPass {
    /// How many draws it made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub draws: Option<u64>,
    /// How many instances those drew in all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instances: Option<u64>,
    /// How wide the picture it drew into is, in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture_width: Option<u64>,
    /// How high it is, in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture_height: Option<u64>,
    /// How many vertices the draws were made of, one drawn twice counted twice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertices: Option<u64>,
    /// How many times the vertex shader ran. A card may run it once for a vertex that triangles drawn
    /// close together share, so this is fewer than `vertices` where the meshes say which are shared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertex_shader_runs: Option<u64>,
    /// How many triangles those made, or lines or points for a pass that draws these.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triangles: Option<u64>,
    /// How many of them were left once those outside the picture were dropped and those across its
    /// edge cut, which may make more than one of one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triangles_after_clipping: Option<u64>,
    /// How many times the pixel shader ran. A card runs it a little past a triangle's edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pixel_shader_runs: Option<u64>,
    /// How many dispatches it made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dispatches: Option<u64>,
    /// How many workgroups those were of in all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workgroups: Option<u64>,
    /// How many times the compute shader ran, once for each invocation in a workgroup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compute_shader_runs: Option<u64>,
    /// How many rays its compute shader traced, each ray query it started counted once. Absent for a
    /// pass whose shader traces none, and for rays another kind of shader traces.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rays_traced: Option<u64>,
    /// How many triangles the structure it traced those through holds, each mesh's once however often
    /// it is placed. This and those of the structure after it are absent where `rays_traced` is, and
    /// for a pass that may trace through several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structure_triangles: Option<u64>,
    /// How many meshes are placed in the structure where a ray may hit them, each copy counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structure_placings: Option<u64>,
    /// How many bytes of the card's memory the structure takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structure_bytes: Option<u64>,
    /// How many of the boxes around its placed meshes 1000 points lie in, spread evenly over the box
    /// around them all: 2000 where a point lies in two on average. A mesh that bends counts by its box
    /// as it was bent when the structure was built. Absent where the node that built the structure said
    /// no boxes, and where the box around them all is flat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structure_boxes_around_1000_points: Option<u64>,
    /// How many of those boxes 1000 lines through the box around them all pass through, spread evenly
    /// over every place and direction, were nothing in their way. A flat mesh, whose box holds no
    /// point, counts here. Absent where the node that built the structure said no boxes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structure_boxes_met_by_1000_rays: Option<u64>,
    /// How many bytes it copied from memory the processor writes into the card's own. What a node
    /// writes straight into memory the card reads is no copy, and is not in it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_uploaded: Option<u64>,
    /// How many triangles it built from nothing the structures of that rays are traced through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triangles_built_for_rays: Option<u64>,
    /// How many triangles it moved to where they are now in structures built before, which costs
    /// less than building them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triangles_refitted_for_rays: Option<u64>,
    /// How many copies of meshes it placed in the scenes rays are traced through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instances_placed_for_rays: Option<u64>,
}
