// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stage's sounds as `tatolab.scene._native` hands them to Python.

use std::path::PathBuf;

use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};

use crate::PySceneStage;
use crate::bytes_handed_to_python::float_bytes;
use crate::sound_files::decoded_sound;

/// Each sound of `stage`, its `SpatialAudio` prims that name a file, in prim order: a dict of its
/// `path`, `file`, whether it is `spatial`, `loops`, is played `from_the_stage_start` and
/// `stops_at_the_end_time`, its `start`, `end` and `media_offset` in seconds, its `gain`, whether
/// the `gain_changes` over time, and `full_volume_within`, in meters or `None`. Those under an
/// invisible or inactive prim, and those inside an instance, are left out.
#[pyfunction]
fn sounds_of<'py>(
    python: Python<'py>,
    stage: PyRef<'py, PySceneStage>,
) -> PyResult<Vec<Bound<'py, PyDict>>> {
    stage
        .stage
        .sounds()?
        .into_iter()
        .map(|sound| {
            let row = PyDict::new(python);
            row.set_item("path", sound.path)?;
            row.set_item("file", sound.file)?;
            row.set_item("spatial", sound.spatial)?;
            row.set_item("loops", sound.playback.loops)?;
            row.set_item("from_the_stage_start", sound.playback.from_the_stage_start)?;
            row.set_item(
                "stops_at_the_end_time",
                sound.playback.stops_at_the_end_time,
            )?;
            row.set_item("start", sound.start)?;
            row.set_item("end", sound.end)?;
            row.set_item("media_offset", sound.media_offset)?;
            row.set_item("gain", sound.gain)?;
            row.set_item("gain_changes", sound.gain_changes)?;
            row.set_item("full_volume_within", sound.full_volume_within)?;
            Ok(row)
        })
        .collect()
}

/// How loud the sound at `path` of `stage` is played at `time_code`.
#[pyfunction]
fn gain_of_the_sound_at(
    stage: PyRef<'_, PySceneStage>,
    path: &str,
    time_code: f64,
) -> PyResult<f64> {
    Ok(stage.stage.gain_of_the_sound_at(path, time_code)?)
}

/// The path of the first visible camera of `stage`, or `None` for a stage without one.
#[pyfunction]
fn first_visible_camera(stage: PyRef<'_, PySceneStage>) -> PyResult<Option<String>> {
    Ok(stage.stage.first_visible_camera()?)
}

/// How many time codes a second of the time line of `stage` holds, and how many meters one of its
/// units is.
#[pyfunction]
fn time_and_length_units(stage: PyRef<'_, PySceneStage>) -> PyResult<(f64, f64)> {
    Ok(stage.stage.time_and_length_units()?)
}

/// The MP3 or WAV file at `path` as `(samples a second, channels, samples)`: the samples are
/// little-endian 32-bit floats, one of each channel after another. Raises `ValueError` for a file
/// that does not decode.
#[pyfunction]
fn sound_samples(python: Python<'_>, path: PathBuf) -> PyResult<(u32, usize, Bound<'_, PyBytes>)> {
    let decoded = python.detach(|| decoded_sound(&path))?;
    Ok((
        decoded.sample_rate,
        decoded.channels,
        float_bytes(python, &decoded.samples)?,
    ))
}

/// Add what this module hands on to `module`.
pub fn add_to(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(sounds_of, module)?)?;
    module.add_function(wrap_pyfunction!(gain_of_the_sound_at, module)?)?;
    module.add_function(wrap_pyfunction!(first_visible_camera, module)?)?;
    module.add_function(wrap_pyfunction!(time_and_length_units, module)?)?;
    module.add_function(wrap_pyfunction!(sound_samples, module)?)
}
