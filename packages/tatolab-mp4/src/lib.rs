// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;
use std::sync::Arc;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

pub mod mp4_take_file;
pub mod mp4_take_writer;
pub mod silent_aac_access_unit;
pub mod take_storage;
pub mod video_track_description;

use crate::mp4_take_file::AacConfiguration;
use crate::mp4_take_writer::{Mp4TakeWriter, TakeMedia, TakeNotice};
use crate::video_track_description::VideoCodec;

/// One take, written by a thread of its own until it is closed.
#[pyclass(name = "Mp4TakeWriter", frozen)]
struct Mp4TakeWriterForPython {
    writer: Mp4TakeWriter,
}

#[pymethods]
impl Mp4TakeWriterForPython {
    #[new]
    #[pyo3(signature = (folder, file_stem, *, expects_sound))]
    fn new(folder: PathBuf, file_stem: String, expects_sound: bool) -> PyResult<Self> {
        Ok(Self {
            writer: Mp4TakeWriter::start(folder, file_stem, expects_sound)?,
        })
    }

    /// Hand over one access unit of `codec`, `"h264"` or `"h265"`, in Annex B form.
    #[pyo3(signature = (codec, access_unit, timestamp_ns, *, keyframe, wait_for_room))]
    fn write_picture(
        &self,
        python: Python<'_>,
        codec: &str,
        access_unit: Vec<u8>,
        timestamp_ns: i64,
        keyframe: bool,
        wait_for_room: bool,
    ) -> PyResult<()> {
        let codec = match codec {
            "h264" => VideoCodec::H264,
            "h265" => VideoCodec::H265,
            _ => {
                return Err(PyValueError::new_err(format!(
                    "a take holds h264 or h265 video, not {codec:?}"
                )));
            }
        };
        let picture = TakeMedia::Picture {
            codec,
            access_unit,
            keyframe,
            timestamp_ns,
        };
        python.detach(|| self.writer.write(picture, wait_for_room));
        Ok(())
    }

    /// Hand over one AAC-LC access unit with no ADTS header.
    #[pyo3(signature = (configuration, access_unit, timestamp_ns, *, wait_for_room))]
    fn write_sound(
        &self,
        python: Python<'_>,
        configuration: &AacConfigurationForPython,
        access_unit: Vec<u8>,
        timestamp_ns: i64,
        wait_for_room: bool,
    ) {
        let sound = TakeMedia::Sound {
            access_unit,
            configuration: Arc::clone(&configuration.configuration),
            timestamp_ns,
        };
        python.detach(|| self.writer.write(sound, wait_for_room));
    }

    /// Why some or all of the show is not reaching the file now, if it is not.
    #[getter]
    fn trouble(&self) -> Option<String> {
        self.writer.trouble()
    }

    /// The file being written now, once the first keyframe came.
    #[getter]
    fn file_being_written(&self) -> Option<PathBuf> {
        self.writer.file_being_written()
    }

    /// What the writer did since the last call, as `(level, message)`.
    fn take_notices(&self) -> Vec<(&'static str, String)> {
        self.writer
            .take_notices()
            .into_iter()
            .map(|notice| match notice {
                TakeNotice::Info(message) => ("info", message),
                TakeNotice::Warn(message) => ("warn", message),
            })
            .collect()
    }

    /// End the take, once everything handed over is on the disk.
    fn close(&self, python: Python<'_>) {
        python.detach(|| self.writer.close());
    }
}

/// How a track of AAC-LC is decoded.
#[pyclass(name = "AacConfiguration", frozen)]
struct AacConfigurationForPython {
    configuration: Arc<AacConfiguration>,
}

#[pymethods]
impl AacConfigurationForPython {
    #[new]
    fn new(audio_specific_config: Vec<u8>, sample_rate: u32, channel_count: u16) -> PyResult<Self> {
        if sample_rate == 0 || u16::try_from(sample_rate).is_err() {
            return Err(PyValueError::new_err(format!(
                "a take holds sound of 1 to 65535 samples a second, not {sample_rate}"
            )));
        }
        Ok(Self {
            configuration: Arc::new(AacConfiguration {
                audio_specific_config,
                sample_rate,
                channel_count,
            }),
        })
    }
}

#[pymodule]
fn _mp4_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<AacConfigurationForPython>()?;
    module.add_class::<Mp4TakeWriterForPython>()?;
    Ok(())
}
