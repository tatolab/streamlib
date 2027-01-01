// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What `tatolab.scene._native` reads of a scene file without opening it as a stage, and the
//! shapes it hands on as bytes.

use std::path::PathBuf;

use openusd::gf;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::{gltf_scene_layer, scene_stage_layers};

/// How long the first animation of the glTF or GLB file at `path` is, in seconds, or `None` for a
/// file with none. Raises `ValueError` for a file that does not read.
#[pyfunction]
fn gltf_animation_length(path: PathBuf) -> PyResult<Option<f64>> {
    Ok(gltf_scene_layer::animation_length_of_the_gltf_scene(&path)?)
}

/// The default prim the USD file at `path` names, which a Model adds of it, or `None` where it
/// names none. Raises `ValueError` for a file that does not read.
#[pyfunction]
fn default_prim_of(path: PathBuf) -> PyResult<Option<String>> {
    Ok(scene_stage_layers::default_prim_of(&path)?)
}

/// The corners of `triangles` as little-endian 32-bit floats.
pub(crate) fn as_floats<'py>(py: Python<'py>, triangles: &[[gf::Vec3d; 3]]) -> Bound<'py, PyBytes> {
    let numbers = triangles.iter().flatten().flat_map(|at| [at.x, at.y, at.z]);
    let bytes: Vec<u8> = numbers
        .flat_map(|number| (number as f32).to_le_bytes())
        .collect();
    PyBytes::new(py, &bytes)
}

/// Add what this module hands to Python to `module`.
pub(crate) fn add_to(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(default_prim_of, module)?)?;
    module.add_function(wrap_pyfunction!(gltf_animation_length, module)?)?;
    Ok(())
}
