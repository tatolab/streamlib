// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stage's sounds as `tatolab.scene._native` hands them to Python.

use std::path::PathBuf;

use pyo3::buffer::{Element, PyBuffer};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};

use crate::PySceneStage;
use crate::bytes_handed_to_python::float_bytes;
use crate::sound_files::decoded_sound;
use crate::sounds_mixed::{BANDS, HeardByAnEar, HeardSound, Loudness, mixed};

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

/// The rows of `N` numbers the array `held` is made of.
fn rows_of<const N: usize, T: Element>(held: &Bound<'_, PyAny>) -> PyResult<Vec<[T; N]>> {
    let numbers = PyBuffer::<T>::get(held)?.to_vec(held.py())?;
    let (rows, left_over) = numbers.as_chunks::<N>();
    if left_over.is_empty() {
        Ok(rows.to_vec())
    } else {
        Err(PyValueError::new_err(format!(
            "{} numbers are not rows of {N}",
            numbers.len()
        )))
    }
}

/// The next `count` samples of some sounds as `float32`s: all of the left ear's, then the right's,
/// then what goes to the echo. `bands` are three arrays of `int16`s that hold every file's channels
/// end to end, each followed by its first sample again, the two lower bands at half the rate.
///
/// The other arrays have two rows a sound, its left ear's and then its right's. `channels` holds
/// `int64`s: where the file's channel begins in the lower bands and in the highest, how many samples
/// long it is there, whether it loops, and whether it starts mid-file. `samples` holds `float64`s:
/// the sample of the file it is read from and the one it is read towards, and those it sounds from
/// and until. `loudness` holds `float32`s: how loud each band is at the block's start, then at its
/// end; `echoed`, with one row a sound, the same of what the left ear hears for the echo. Raises
/// `ValueError` for a channel past what `bands` hold.
#[pyfunction]
fn mixed_sounds<'py>(
    python: Python<'py>,
    bands: [PyBuffer<i16>; BANDS],
    channels: &Bound<'py, PyAny>,
    samples: &Bound<'py, PyAny>,
    loudness: &Bound<'py, PyAny>,
    echoed: &Bound<'py, PyAny>,
    count: usize,
) -> PyResult<Bound<'py, PyBytes>> {
    let channels = rows_of::<5, i64>(channels)?;
    let samples = rows_of::<4, f64>(samples)?;
    let loudness = rows_of::<{ 2 * BANDS }, f32>(loudness)?;
    let echoed = rows_of::<{ 2 * BANDS }, f32>(echoed)?;
    if [channels.len(), samples.len(), loudness.len()] != [2 * echoed.len(); 3] {
        return Err(PyValueError::new_err(
            "each sound has two rows of every array, and one of what is echoed",
        ));
    }
    let heard = (channels.iter().zip(&samples).zip(&loudness))
        .map(|((channel, samples), loudness)| {
            let [lower, highest, length, loops, starts_mid_file] = *channel;
            let [first, last, sounds_from, sounds_until] = *samples;
            let held_at = |at: i64| {
                usize::try_from(at)
                    .map_err(|_| PyValueError::new_err(format!("no channel is at {at}")))
            };
            Ok(HeardByAnEar {
                starts: [held_at(lower)?, held_at(highest)?],
                length: held_at(length)?,
                loops: loops != 0,
                first,
                last,
                sounds_from,
                sounds_until,
                starts_mid_file: starts_mid_file != 0,
                loudness: Loudness::at_both_ends(loudness),
            })
        })
        .collect::<PyResult<Vec<_>>>()?;
    let sounds: Vec<HeardSound> = (heard.as_chunks::<2>().0.iter().zip(&echoed))
        .map(|(ears, echoed)| HeardSound {
            ears: *ears,
            echoed: Loudness::at_both_ends(echoed),
        })
        .collect();
    let [lowest, middle, highest] = bands.each_ref().map(|band| band.as_slice(python));
    let (Some(lowest), Some(middle), Some(highest)) = (lowest, middle, highest) else {
        return Err(PyValueError::new_err("a band is not held end to end"));
    };
    let block = mixed([lowest, middle, highest], &sounds, count)
        .map_err(|why| PyValueError::new_err(why.to_string()))?;
    let [left, right] = block.ears;
    float_bytes(python, &[left, right, block.to_echo].concat())
}

/// Add what this module hands on to `module`.
pub fn add_to(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(sounds_of, module)?)?;
    module.add_function(wrap_pyfunction!(gain_of_the_sound_at, module)?)?;
    module.add_function(wrap_pyfunction!(first_visible_camera, module)?)?;
    module.add_function(wrap_pyfunction!(time_and_length_units, module)?)?;
    module.add_function(wrap_pyfunction!(sound_samples, module)?)?;
    module.add_function(wrap_pyfunction!(mixed_sounds, module)?)
}
