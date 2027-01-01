// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use streamlib_video_bitstream::VideoCodecElementaryStream;

#[cfg(test)]
mod encoded_test_source;
#[cfg(test)]
mod mp4_file_as_a_player_reads_it;
mod mp4_take_file;
mod mp4_take_writer;
mod take_storage;
#[cfg(test)]
mod take_storage_in_memory;
mod video_track_description;

use crate::mp4_take_writer::{EncodedPicture, Mp4TakeWriter, TakeNotice, WhenTheDiskIsBehind};

/// One take, written by a thread of its own until it is closed.
#[pyclass(name = "Mp4TakeWriter", frozen)]
struct Mp4TakeWriterForPython {
    writer: Mp4TakeWriter,
}

#[pymethods]
impl Mp4TakeWriterForPython {
    #[new]
    #[pyo3(signature = (folder, file_stem))]
    fn new(folder: PathBuf, file_stem: String) -> PyResult<Self> {
        Ok(Self {
            writer: Mp4TakeWriter::start(folder, file_stem)?,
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
            "h264" => VideoCodecElementaryStream::H264,
            "h265" => VideoCodecElementaryStream::H265,
            _ => {
                return Err(PyValueError::new_err(format!(
                    "a take holds h264 or h265 video, not {codec:?}"
                )));
            }
        };
        let picture = EncodedPicture {
            codec,
            access_unit,
            keyframe,
            timestamp_ns,
        };
        let when_the_disk_is_behind = if wait_for_room {
            WhenTheDiskIsBehind::Wait
        } else {
            WhenTheDiskIsBehind::LeavePicturesOut
        };
        python.detach(|| self.writer.write(picture, when_the_disk_is_behind));
        Ok(())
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

#[pymodule]
fn _mp4_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Mp4TakeWriterForPython>()?;
    Ok(())
}
