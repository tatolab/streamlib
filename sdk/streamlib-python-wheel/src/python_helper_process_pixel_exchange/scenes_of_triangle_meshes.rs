// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Scenes the parent builds over the meshes of a geometry buffer this helper
//! filled, and places again as they move.

use pyo3::prelude::*;
use pyo3::types::PyDict;

use super::{HelperProcessGpuExchangeClient, escalate_round_trip_to_parent, response_field};

impl HelperProcessGpuExchangeClient {
    /// Build a scene over the meshes of the geometry buffer `surface_id`, whose
    /// corners are `stride` bytes with the position `position_offset` in, and
    /// take back the id it registered the result under.
    pub(crate) fn build_scene_of_triangle_meshes(
        &self,
        python: Python<'_>,
        label: &str,
        surface_id: &str,
        (stride, position_offset): (u32, u32),
        meshes_hex: &str,
        placed_hex: &str,
    ) -> PyResult<String> {
        let op = PyDict::new(python);
        op.set_item("op", "build_scene_of_triangle_meshes")?;
        op.set_item("label", label)?;
        op.set_item("surface_id", surface_id)?;
        op.set_item("stride", stride)?;
        op.set_item("position_offset", position_offset)?;
        op.set_item("meshes_hex", meshes_hex)?;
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
