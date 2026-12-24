// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The audio device seam on Windows, which opens no device yet.

use crate::core::context::{
    AudioCaptureDeviceListing, AudioCaptureStream, AudioDeviceBackend, AudioDeviceStreamRequest,
    AudioPlaybackStream,
};
use crate::core::{Error, Result};

/// A backend that refuses to list devices and refuses every stream, by name.
pub(crate) struct RefusingAudioDeviceBackend;

impl AudioDeviceBackend for RefusingAudioDeviceBackend {
    fn backend_name(&self) -> &'static str {
        "windows-refusing"
    }

    fn list_capture_devices(&self) -> Result<AudioCaptureDeviceListing> {
        Err(Error::NotSupported(
            "listing sound devices is not supported on Windows yet".to_owned(),
        ))
    }

    fn open_capture_stream(
        &self,
        request: &AudioDeviceStreamRequest,
    ) -> Result<Box<dyn AudioCaptureStream>> {
        Err(refusal_of_a_stream("capture", request))
    }

    fn open_playback_stream(
        &self,
        request: &AudioDeviceStreamRequest,
    ) -> Result<Box<dyn AudioPlaybackStream>> {
        Err(refusal_of_a_stream("playback", request))
    }
}

fn refusal_of_a_stream(direction: &str, request: &AudioDeviceStreamRequest) -> Error {
    let named_device = request
        .device_id
        .as_deref()
        .map(|device_id| format!(" — '{device_id}' cannot be opened"))
        .unwrap_or_default();
    Error::NotSupported(format!(
        "sound {direction} is not supported on Windows yet{named_device}"
    ))
}

#[cfg(test)]
mod tests;
