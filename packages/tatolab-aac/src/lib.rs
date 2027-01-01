// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::buffer::PyBuffer;
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use std::sync::{Mutex, PoisonError};

pub mod aac_encoder_refusal;
pub mod audio_window_to_aac_access_unit_encoder;

use crate::audio_window_to_aac_access_unit_encoder::AudioWindowToAacAccessUnitEncoder;

/// Encodes windows of 1024 samples at 48 kHz into AAC-LC access units.
///
/// A node builds one off the frame thread and its frames encode with it, so it is sendable; the
/// lock only makes it shareable, as every call already holds pyo3's exclusive borrow of it.
#[pyclass(name = "AudioWindowToAacAccessUnitEncoder")]
struct AudioWindowToAacAccessUnitEncoderForPython {
    encoder: Mutex<AudioWindowToAacAccessUnitEncoder>,
}

#[pymethods]
impl AudioWindowToAacAccessUnitEncoderForPython {
    #[new]
    fn new(bitrate_bps: u32) -> Self {
        Self {
            encoder: Mutex::new(AudioWindowToAacAccessUnitEncoder::new(bitrate_bps)),
        }
    }

    /// Every access unit one window of interleaved samples completes, as `(bytes, timestamp_ns)`.
    fn encode_one_window<'py>(
        &mut self,
        python: Python<'py>,
        interleaved_samples: PyBuffer<f32>,
        channels: u32,
        timestamp_ns: i64,
    ) -> PyResult<Vec<(Bound<'py, PyBytes>, i64)>> {
        let interleaved_samples = interleaved_samples.to_vec(python)?;
        let access_units = self.encoder_borrowed().encode_one_window(
            &interleaved_samples,
            channels,
            timestamp_ns,
        )?;
        Ok(access_units
            .into_iter()
            .map(|access_unit| {
                (
                    PyBytes::new(python, &access_unit.bytes),
                    access_unit.timestamp_ns,
                )
            })
            .collect())
    }

    /// The channel count and hex-encoded `AudioSpecificConfig` a new encoder owes the output
    /// port, once.
    fn take_stream_facts_owed_to_the_port(&mut self) -> Option<(u16, String)> {
        self.encoder_borrowed()
            .take_stream_facts_owed_to_the_port()
            .map(|facts| (facts.channel_count, facts.codec_configuration_hex))
    }

    #[getter]
    fn access_units_encoded(&self) -> u64 {
        self.encoder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .access_units_encoded()
    }
}

impl AudioWindowToAacAccessUnitEncoderForPython {
    fn encoder_borrowed(&mut self) -> &mut AudioWindowToAacAccessUnitEncoder {
        self.encoder
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

#[pymodule]
fn _aac_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<AudioWindowToAacAccessUnitEncoderForPython>()
}
