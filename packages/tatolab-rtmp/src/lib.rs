// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

pub mod flv_tags;
pub mod live_media_queue;
pub mod live_stream_publisher;
pub mod rtmp_ingest_address;
pub mod rtmp_publish_connection;
#[cfg(test)]
mod rtmp_publish_loopback;

use crate::live_media_queue::{AacConfiguration, LiveMedia, LiveTracks, StampedLiveMedia};
use crate::live_stream_publisher::{LiveStreamNotice, LiveStreamPublisher};
use crate::rtmp_ingest_address::{RtmpIngestAddress, RtmpIngestAddressRefusal};

impl From<RtmpIngestAddressRefusal> for PyErr {
    fn from(refusal: RtmpIngestAddressRefusal) -> Self {
        PyValueError::new_err(refusal.to_string())
    }
}

/// Where a live stream is sent.
#[pyclass(name = "RtmpIngestAddress", frozen)]
struct RtmpIngestAddressForPython {
    address: RtmpIngestAddress,
}

#[pymethods]
impl RtmpIngestAddressForPython {
    #[new]
    fn new(server_url: &str, stream_key: &str) -> PyResult<Self> {
        Ok(Self {
            address: RtmpIngestAddress::parse(server_url, stream_key)?,
        })
    }

    #[getter]
    fn host(&self) -> &str {
        &self.address.host
    }

    fn __repr__(&self) -> String {
        format!("<RtmpIngestAddress at {}>", self.address.host)
    }
}

/// One live stream, kept going by a thread of its own until it is closed.
#[pyclass(name = "LiveStreamPublisher", frozen)]
struct LiveStreamPublisherForPython {
    publisher: LiveStreamPublisher,
}

#[pymethods]
impl LiveStreamPublisherForPython {
    #[new]
    #[pyo3(signature = (address, *, video, audio))]
    fn new(address: &RtmpIngestAddressForPython, video: bool, audio: bool) -> PyResult<Self> {
        Ok(Self {
            publisher: LiveStreamPublisher::start(
                address.address.clone(),
                LiveTracks { video, audio },
            )?,
        })
    }

    /// Queue one H.264 access unit in Annex B form.
    fn publish_picture(&self, access_unit: Vec<u8>, timestamp_ns: i64, keyframe: bool) {
        self.publisher.publish(StampedLiveMedia {
            media: LiveMedia::Picture {
                access_unit,
                keyframe,
            },
            timestamp_ns,
        });
    }

    /// Queue one AAC access unit with no ADTS header.
    fn publish_sound(
        &self,
        access_unit: Vec<u8>,
        timestamp_ns: i64,
        configuration: &AacConfigurationForPython,
    ) {
        self.publisher.publish(StampedLiveMedia {
            media: LiveMedia::Sound {
                access_unit,
                configuration: configuration.configuration.clone(),
            },
            timestamp_ns,
        });
    }

    /// Why the live stream failed to open or was cut, until the server takes it again.
    #[getter]
    fn not_live_because(&self) -> Option<String> {
        self.publisher.not_live_because()
    }

    /// What the publisher did since the last call, as `(level, message)`.
    fn take_notices(&self) -> Vec<(&'static str, String)> {
        self.publisher
            .take_notices()
            .into_iter()
            .map(|notice| match notice {
                LiveStreamNotice::Info(message) => ("info", message),
                LiveStreamNotice::Warn(message) => ("warn", message),
            })
            .collect()
    }

    #[getter]
    fn is_live(&self) -> bool {
        self.publisher.is_live()
    }

    /// The pictures and the sounds sent so far.
    #[getter]
    fn media_sent(&self) -> (u64, u64) {
        self.publisher.media_sent()
    }

    /// End the live stream, telling the server so.
    fn close(&self, python: Python<'_>) {
        python.detach(|| self.publisher.close());
    }
}

/// The configuration a track of AAC is decoded with.
#[pyclass(name = "AacConfiguration", frozen)]
struct AacConfigurationForPython {
    configuration: Arc<AacConfiguration>,
}

#[pymethods]
impl AacConfigurationForPython {
    #[new]
    fn new(audio_specific_config: Vec<u8>, sample_rate: u32, channel_count: u32) -> Self {
        Self {
            configuration: Arc::new(AacConfiguration {
                audio_specific_config,
                sample_rate,
                channel_count,
            }),
        }
    }
}

#[pymodule]
fn _rtmp_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<AacConfigurationForPython>()?;
    module.add_class::<LiveStreamPublisherForPython>()?;
    module.add_class::<RtmpIngestAddressForPython>()?;
    Ok(())
}
