// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab.scene._native`: the Scene node's USD stage, in Rust, for its Python node.

pub mod gltf_scene_layer;
pub mod scene_refusal;
pub mod scene_stage;

use std::path::PathBuf;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::scene_refusal::SceneRefusal;

fn raised(refusal: SceneRefusal) -> PyErr {
    PyValueError::new_err(refusal.to_string())
}

/// One Scene node's stage, opened from a scene file under its override layer.
#[pyclass(name = "SceneStage", module = "tatolab.scene._native", unsendable)]
struct PySceneStage {
    stage: scene_stage::SceneStage,
}

#[pymethods]
impl PySceneStage {
    /// Open the scene file at `source` under the override layer `overrides_usda`, writing what the
    /// stage reads from into `scratch_folder`. Raises `ValueError` saying why a file cannot open.
    #[new]
    fn open(source: PathBuf, overrides_usda: &str, scratch_folder: PathBuf) -> PyResult<Self> {
        let stage = scene_stage::SceneStage::open(&source, overrides_usda, &scratch_folder)
            .map_err(raised)?;
        Ok(Self { stage })
    }

    /// Every prim as `(path, type_name)`, parents before their children.
    fn prims(&self) -> PyResult<Vec<(String, String)>> {
        Ok(self
            .stage
            .prims()
            .map_err(raised)?
            .into_iter()
            .map(|prim| (prim.path, prim.type_name))
            .collect())
    }

    /// Move the prim at `prim_path` to `(x, y, z)`, authored in the override layer.
    fn set_translate(&self, prim_path: &str, translate: (f64, f64, f64)) -> PyResult<()> {
        self.stage
            .set_translate(prim_path, [translate.0, translate.1, translate.2])
            .map_err(raised)
    }

    /// The translate the prim at `prim_path` composes to, or `None`.
    fn translate_of(&self, prim_path: &str) -> PyResult<Option<(f64, f64, f64)>> {
        Ok(self
            .stage
            .translate_of(prim_path)
            .map_err(raised)?
            .map(|[x, y, z]| (x, y, z)))
    }

    /// The override layer as USDA text: every edit, and nothing of the scene file.
    fn overrides_usda(&self) -> PyResult<String> {
        self.stage.overrides_usda().map_err(raised)
    }
}

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PySceneStage>()?;
    Ok(())
}
