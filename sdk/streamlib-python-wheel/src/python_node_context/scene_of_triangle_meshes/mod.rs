// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The top-level acceleration structure a node builds over the meshes of a
//! geometry buffer, on either access level, and places again as they move.

use std::sync::{Arc, Mutex, PoisonError};

use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::sync::MutexExt as _;
use pyo3::types::PyDict;

use crate::python_helper_process_pixel_exchange::{
    HelperProcessGpuExchangeClient, meshes_built_again_pass_wire_entry,
};
use crate::python_node_context::PythonGeometryBuffer;
use crate::python_node_context::gpu_unreachable_from_a_helper_process_error;
use crate::python_node_context::kernel_wire_encoding::{
    encode_little_endian_u32_hex, encode_lowercase_hex,
};
use crate::python_node_context::kernels::PythonAccelerationStructureHandle;

/// The bytes one placed mesh takes: its row-major 3×4 transform as twelve
/// `float32`s, then its mesh and its mask, each a `uint32`.
const PLACED_MESH_BYTES: usize = 56;

/// The bytes the box around a mesh takes: two corners of three `float32`s.
const BOX_BYTES: usize = 24;

/// Refuse `placed` unless it is a whole number of placed meshes, and at least
/// one.
fn refuse_unless_placed_meshes(placed: &[u8]) -> PyResult<()> {
    if placed.is_empty() || !placed.len().is_multiple_of(PLACED_MESH_BYTES) {
        return Err(PyValueError::new_err(format!(
            "`placed` holds {} byte(s); it is at least one record of {PLACED_MESH_BYTES}: a \
             row-major 3×4 transform as twelve float32s, then the mesh and its mask, each a uint32",
            placed.len()
        )));
    }
    Ok(())
}

/// Refuse `boxes` unless it is empty or holds one for each of `mesh_count`
/// meshes.
fn refuse_unless_boxes_of(boxes: &[u8], mesh_count: usize) -> PyResult<()> {
    if boxes.is_empty() || boxes.len() == BOX_BYTES * mesh_count {
        return Ok(());
    }
    Err(PyValueError::new_err(format!(
        "`boxes` holds {} byte(s), and {mesh_count} mesh(es) take {BOX_BYTES} each: the lowest and \
         then the highest corner of the box around a mesh's corners, three float32s each",
        boxes.len()
    )))
}

/// The placed meshes of `placed` that differ from those in their places in
/// `held`: the runs of them, each its first and how many, one after another,
/// and their bytes. `None` where one holds more of them than the other.
fn replaced_runs(held: &[u8], placed: &[u8]) -> Option<(Vec<u32>, Vec<u8>)> {
    if held.len() != placed.len() {
        return None;
    }
    let (mut runs, mut bytes) = (Vec::new(), Vec::new());
    let mut run_ends = None;
    let (held, _) = held.as_chunks::<PLACED_MESH_BYTES>();
    let (placed, _) = placed.as_chunks::<PLACED_MESH_BYTES>();
    for (place, (was, is)) in held.iter().zip(placed).enumerate() {
        if was == is {
            continue;
        }
        if run_ends == Some(place) {
            *runs.last_mut()? += 1;
        } else {
            runs.extend([u32::try_from(place).ok()?, 1]);
        }
        run_ends = Some(place + 1);
        bytes.extend_from_slice(is);
    }
    Some((runs, bytes))
}

/// Refuse a geometry buffer created without the usage a build reads it as.
fn refuse_corners_no_build_reads(corners: &PythonGeometryBuffer) -> PyResult<()> {
    if corners.usage.contains(&"acceleration_structure_input") {
        return Ok(());
    }
    Err(PyValueError::new_err(format!(
        "this geometry buffer was created for {:?}; create it with \
         \"acceleration_structure_input\" among its usages",
        corners.usage
    )))
}

/// The wire entry of the pass building `meshes` of `structure` again, each a
/// mesh and its first corner in `corners`.
pub(super) fn meshes_built_again_pass<'py>(
    python: Python<'py>,
    structure: &PythonAccelerationStructureHandle,
    corners: &PythonGeometryBuffer,
    meshes: &[(u32, u32)],
    (stride, position_offset): (u32, u32),
    name: Option<&str>,
) -> PyResult<Bound<'py, PyDict>> {
    if !structure.is_top_level {
        return Err(PyTypeError::new_err(
            "a bottom-level structure holds no meshes to build again; pass the scene \
             `build_scene_of_triangle_meshes` returned",
        ));
    }
    refuse_corners_no_build_reads(corners)?;
    if meshes.is_empty() {
        return Err(PyValueError::new_err(
            "`meshes` is empty; name at least one `(mesh, first corner)` to build again",
        ));
    }
    let named: Vec<u32> = meshes
        .iter()
        .flat_map(|(mesh, first_corner)| [*mesh, *first_corner])
        .collect();
    meshes_built_again_pass_wire_entry(
        python,
        &structure.acceleration_structure_id,
        &corners.surface_id,
        &encode_little_endian_u32_hex(&named),
        (stride, position_offset),
        name,
    )
}

/// Build what `build_scene_of_triangle_meshes` does on either access level.
#[expect(
    clippy::too_many_arguments,
    reason = "the Python signature, one argument each"
)]
pub(crate) fn build_scene_of_triangle_meshes_through_the_helper_process_exchange(
    helper_process_exchange_client: Option<&Arc<HelperProcessGpuExchangeClient>>,
    python: Python<'_>,
    vertices: &PythonGeometryBuffer,
    stride: u32,
    meshes: &[(u32, u32)],
    placed: &[u8],
    position_offset: u32,
    label: &str,
    built_again: &[u32],
    boxes: &[u8],
) -> PyResult<PythonAccelerationStructureHandle> {
    refuse_corners_no_build_reads(vertices)?;
    refuse_unless_placed_meshes(placed)?;
    refuse_unless_boxes_of(boxes, meshes.len())?;
    let corners: Vec<u32> = meshes
        .iter()
        .flat_map(|(first_vertex, vertex_count)| [*first_vertex, *vertex_count])
        .collect();
    let Some(exchange_client) = helper_process_exchange_client else {
        return Err(gpu_unreachable_from_a_helper_process_error());
    };
    Ok(PythonAccelerationStructureHandle {
        acceleration_structure_id: exchange_client.build_scene_of_triangle_meshes(
            python,
            label,
            &vertices.surface_id,
            (stride, position_offset),
            (
                &encode_little_endian_u32_hex(&corners),
                &encode_little_endian_u32_hex(built_again),
                &encode_lowercase_hex(boxes),
            ),
            &encode_lowercase_hex(placed),
        )?,
        is_top_level: true,
        structure_label: label.to_string(),
        placed_held: Mutex::new(Some(placed.to_vec())),
        helper_process_exchange_client: Some(Arc::clone(exchange_client)),
    })
}

impl PythonAccelerationStructureHandle {
    pub(super) fn place_the_meshes(&self, python: Python<'_>, placed: &[u8]) -> PyResult<()> {
        if !self.is_top_level {
            return Err(PyTypeError::new_err(
                "a bottom-level structure places nothing; `place` moves the meshes of a scene \
                 `build_scene_of_triangle_meshes` returned",
            ));
        }
        refuse_unless_placed_meshes(placed)?;
        let Some(exchange_client) = &self.helper_process_exchange_client else {
            return Err(gpu_unreachable_from_a_helper_process_error());
        };
        // Held until the engine answers, so what two threads place is told
        // apart from what the engine holds in the order it takes them.
        let mut placed_held = self
            .placed_held
            .lock_py_attached(python)
            .unwrap_or_else(PoisonError::into_inner);
        // Put back once the engine took the placing: one that failed may have
        // reached it or not, and the next is then sent whole.
        let held = placed_held.take();
        let replaced = held.as_deref().and_then(|held| replaced_runs(held, placed));
        let (runs_hex, bytes) = match &replaced {
            Some((runs, bytes)) => (Some(encode_little_endian_u32_hex(runs)), bytes.as_slice()),
            None => (None, placed),
        };
        if !bytes.is_empty() {
            exchange_client.place_the_meshes_of_a_scene(
                python,
                &self.acceleration_structure_id,
                &encode_lowercase_hex(bytes),
                runs_hex.as_deref(),
            )?;
        }
        *placed_held = Some(placed.to_vec());
        Ok(())
    }
}

#[cfg(test)]
mod tests;
