// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab.scene._native`: the Scene node's USD stage, in Rust, for its Python node.

pub mod gltf_scene_layer;
pub mod scene_drawing;
pub mod scene_refusal;
pub mod scene_stage;

use std::path::PathBuf;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::scene_refusal::SceneRefusal;

impl From<SceneRefusal> for PyErr {
    fn from(refusal: SceneRefusal) -> Self {
        PyValueError::new_err(refusal.to_string())
    }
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
        let stage = scene_stage::SceneStage::open(&source, overrides_usda, &scratch_folder)?;
        Ok(Self { stage })
    }

    /// Every prim as `(path, type_name)`, parents before their children.
    fn prims(&self) -> PyResult<Vec<(String, String)>> {
        Ok(self
            .stage
            .prims()?
            .into_iter()
            .map(|prim| (prim.path, prim.type_name))
            .collect())
    }

    /// The composed value of the prim at `prim_path`'s `xformOp:translate`, or `None`.
    fn translate_of(&self, prim_path: &str) -> PyResult<Option<(f64, f64, f64)>> {
        Ok(self
            .stage
            .translate_of(prim_path)?
            .map(|[x, y, z]| (x, y, z)))
    }

    /// Author `translate` as the prim at `prim_path`'s `xformOp:translate` in the override
    /// layer. Raises `ValueError` for a prim the stage does not hold.
    fn set_translate(&self, prim_path: &str, translate: (f64, f64, f64)) -> PyResult<()> {
        let (x, y, z) = translate;
        Ok(self.stage.set_translate(prim_path, [x, y, z])?)
    }

    /// Drive the prim at `prim_path`'s `attribute` to `value` in the wired layer, which is never
    /// saved. Raises `ValueError` for a prim the stage does not hold or an attribute of a type
    /// no number drives.
    fn drive(&self, prim_path: &str, attribute: &str, value: f64) -> PyResult<()> {
        Ok(self.stage.drive(prim_path, attribute, value)?)
    }

    /// Stop driving the prim at `prim_path`'s `attribute`, so it takes its own value again.
    fn stop_driving(&self, prim_path: &str, attribute: &str) -> PyResult<()> {
        Ok(self.stage.stop_driving(prim_path, attribute)?)
    }

    /// The composed value of the prim at `prim_path`'s `attribute` as a wire drives it: a
    /// number, `(r, g, b)`-like for a three-component attribute, or `None`.
    fn driven_value_of<'py>(
        &self,
        python: Python<'py>,
        prim_path: &str,
        attribute: &str,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        Ok(match self.stage.driven_value_of(prim_path, attribute)? {
            None => None,
            Some(scene_stage::DrivenValue::Number(number)) => {
                Some(number.into_pyobject(python)?.into_any())
            }
            Some(scene_stage::DrivenValue::Triple([x, y, z])) => {
                Some((x, y, z).into_pyobject(python)?.into_any())
            }
        })
    }

    /// The override layer, every edit made to the stage, as USDA text.
    fn overrides_usda(&self) -> PyResult<String> {
        Ok(self.stage.overrides_usda()?)
    }
}

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PySceneStage>()?;
    Ok(())
}
