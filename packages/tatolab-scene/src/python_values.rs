// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The plain tuples and lists the module hands values to Python as.

use openusd::gf;
use pyo3::prelude::*;

use crate::drawing_textures::DrawingView;
use crate::scene_drawing::{self, DrawnCamera};
use crate::scene_stage::DrivenValue;

/// `view` as `DrawingTextures.view` hands it back.
pub(crate) fn py_drawing_view(view: &DrawingView) -> PyDrawingView {
    (
        view.clip_columns.concat(),
        view.eye.into(),
        view.forward.into(),
        view.near,
        view.far,
        view.orthographic,
    )
}

/// A box as `DrawingTextures.bounds` hands it over and `view` takes it back: its lowest and
/// highest corners.
pub(crate) type PyBounds = ((f64, f64, f64), (f64, f64, f64));

pub(crate) fn py_bounds(bounds: gf::Range3d) -> PyBounds {
    (tuple_of(bounds.min()), tuple_of(bounds.max()))
}

/// The box Python handed over as `bounds`.
pub(crate) fn range_of((lowest, highest): PyBounds) -> gf::Range3d {
    gf::Range3d::new(
        <[f64; 3]>::from(lowest).into(),
        <[f64; 3]>::from(highest).into(),
    )
}

/// `point` as the tuple Python takes.
pub(crate) fn tuple_of(point: gf::Vec3d) -> (f64, f64, f64) {
    (point.x, point.y, point.z)
}

/// Three numbers, as Python passes a position, rotation, scale or color.
pub(crate) type PyTriple = (f64, f64, f64);

/// A pose as `SceneStage.pose_of` hands it over: its translate, rotate and scale.
pub(crate) type PyPose = (PyTriple, PyTriple, PyTriple);

/// A prim's pivot and its X, Y and Z axes, as `(pivot, (x, y, z))`.
pub(crate) type PyPivotAndAxes = (PyTriple, (PyTriple, PyTriple, PyTriple));

/// Each of `given` as its input and its numbers.
pub(crate) fn named_numbers(
    given: Vec<scene_drawing::GivenMaterialXValue>,
) -> Vec<(String, Vec<f64>)> {
    given
        .into_iter()
        .map(|value| (value.input, value.numbers))
        .collect()
}

/// One material input as `SceneStage.material_inputs_of` hands it over.
pub(crate) type PyMaterialInput<'py> = (&'static str, Option<Bound<'py, PyAny>>, Option<String>);

/// `[x, y, z]` as the tuple Python takes.
pub(crate) fn triple<T: Into<f64>>([x, y, z]: [T; 3]) -> PyTriple {
    (x.into(), y.into(), z.into())
}

/// What `DrawingTextures.view` hands back.
pub(crate) type PyDrawingView = (Vec<f32>, (f32, f32, f32), (f32, f32, f32), f32, f32, bool);

/// A camera as Python is handed it: its path, half of what it shows across and up, whether it is
/// orthographic, its lens's opening and the distance in focus.
pub(crate) type PyCameraRow = (String, f64, f64, bool, f64, f64);

pub(crate) fn camera_row((camera, [across, up]): (&DrawnCamera, [f64; 2])) -> PyCameraRow {
    let focus_distance = f64::from(camera.focus_distance);
    let path = camera.path.clone();
    (
        path,
        across,
        up,
        camera.orthographic,
        camera.opening(),
        focus_distance,
    )
}

/// `value` as Python has it: a number, a tuple of an attribute's components, or a transform's 16
/// numbers as a list.
pub(crate) fn driven_value_to_python(
    python: Python<'_>,
    value: DrivenValue,
) -> PyResult<Bound<'_, PyAny>> {
    Ok(match value {
        DrivenValue::Number(number) => number.into_pyobject(python)?.into_any(),
        DrivenValue::Pair([x, y]) => (x, y).into_pyobject(python)?.into_any(),
        DrivenValue::Triple([x, y, z]) => (x, y, z).into_pyobject(python)?.into_any(),
        DrivenValue::Quadruple([x, y, z, w]) => (x, y, z, w).into_pyobject(python)?.into_any(),
        DrivenValue::Transform(numbers) => numbers.into_pyobject(python)?.into_any(),
    })
}
