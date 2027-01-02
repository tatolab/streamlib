// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Scenes the parent builds over the meshes of a geometry buffer this helper
//! filled, and places again as they move.

use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::{HelperProcessGpuExchangeClient, escalate_round_trip_to_parent, response_field};

impl HelperProcessGpuExchangeClient {
    /// Build a scene over the meshes of the geometry buffer `surface_id`, whose
    /// corners are `stride` bytes with the position `position_offset` in, those
    /// of its meshes `built_again_hex` names able to be built again and each
    /// lying in its box of `boxes_hex`, and take
    /// back the id it registered the result under.
    pub(crate) fn build_scene_of_triangle_meshes(
        &self,
        python: Python<'_>,
        label: &str,
        surface_id: &str,
        (stride, position_offset): (u32, u32),
        (meshes_hex, built_again_hex, boxes_hex): (&str, &str, &str),
        placed_hex: &str,
    ) -> PyResult<String> {
        let op = PyDict::new(python);
        op.set_item("op", "build_scene_of_triangle_meshes")?;
        op.set_item("label", label)?;
        op.set_item("surface_id", surface_id)?;
        op.set_item("stride", stride)?;
        op.set_item("position_offset", position_offset)?;
        op.set_item("meshes_hex", meshes_hex)?;
        if !built_again_hex.is_empty() {
            op.set_item("built_again_hex", built_again_hex)?;
        }
        if !boxes_hex.is_empty() {
            op.set_item("boxes_hex", boxes_hex)?;
        }
        op.set_item("placed_hex", placed_hex)?;
        let response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        response_field(&response, "handle_id")?.extract()
    }

    /// Place the meshes of a scene this helper built again: those
    /// `replaced_runs_hex` names, or all of them.
    pub(crate) fn place_the_meshes_of_a_scene(
        &self,
        python: Python<'_>,
        acceleration_structure_id: &str,
        placed_hex: &str,
        replaced_runs_hex: Option<&str>,
    ) -> PyResult<()> {
        let op = PyDict::new(python);
        op.set_item("op", "place_the_meshes_of_a_scene")?;
        op.set_item("acceleration_structure_id", acceleration_structure_id)?;
        op.set_item("placed_hex", placed_hex)?;
        if let Some(replaced_runs_hex) = replaced_runs_hex {
            op.set_item("replaced_runs_hex", replaced_runs_hex)?;
        }
        escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op).map(drop)
    }
}

/// One pass of a `declare_frame_program` op building meshes of a scene again,
/// the scene and the geometry buffer of corners named by id until the list's
/// resources are numbered.
pub(crate) fn meshes_built_again_pass_wire_entry<'py>(
    python: Python<'py>,
    acceleration_structure_id: &str,
    corners_surface_id: &str,
    meshes_hex: &str,
    (stride, position_offset): (u32, u32),
    name: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    let entry = PyDict::new(python);
    entry.set_item("kind", "build_meshes_again")?;
    if let Some(name) = name {
        entry.set_item("name", name)?;
    }
    entry.set_item("scene", acceleration_structure_id)?;
    entry.set_item("corners", corners_surface_id)?;
    entry.set_item("stride", stride)?;
    entry.set_item("position_offset", position_offset)?;
    entry.set_item("meshes_hex", meshes_hex)?;
    Ok(entry)
}
