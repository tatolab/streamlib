// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The audio device seam on Windows: WASAPI in shared mode, woken by the device.
//!
//! A stream keeps the format it opened with for its lifetime. Windows converts between it and the
//! device, so a stream can move to a device of another rate or channel count.

mod audio_endpoint_change_listener;
mod audio_endpoints;
mod capture_stream;
mod opened_audio_client;
mod playback_stream;
mod stream_thread_and_device_following;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use windows::Win32::Media::Audio::AUDCLNT_E_SERVICE_NOT_RUNNING;
use windows::Win32::System::Com::CoIncrementMTAUsage;

use crate::core::Result;
use crate::core::context::{
    AudioCaptureDeviceListing, AudioCaptureStream, AudioDeviceBackend, AudioDeviceStreamRequest,
    AudioPlaybackStream, DeviceBackendArmUnavailableReason,
};
use crate::core::error::{DeviceRefusal, WhyTheDeviceRefused};

use audio_endpoints::WindowsAudioEndpoints;
use capture_stream::WasapiCaptureStream;
use playback_stream::WasapiPlaybackStream;

/// Audio over WASAPI.
pub(crate) struct WasapiAudioDeviceBackend {
    endpoints: Arc<WindowsAudioEndpoints>,
}

impl WasapiAudioDeviceBackend {
    /// Reach Windows' audio service, or say why this arm cannot serve.
    ///
    /// A machine with no device attached is still served: Windows hides a jack with nothing in
    /// it, so a device that is missing now is refused by name and may open later.
    pub(crate) fn reach_the_audio_service()
    -> std::result::Result<Self, DeviceBackendArmUnavailableReason> {
        // SAFETY: no arguments. The cookie is let go on purpose: it keeps the process's
        // multithreaded apartment, which every thread that called no `CoInitialize` is in, for as
        // long as the process runs.
        unsafe { CoIncrementMTAUsage() }.map_err(|refusal| {
            DeviceBackendArmUnavailableReason::of(format!("COM did not start: {refusal}"))
        })?;
        let endpoints = WindowsAudioEndpoints::reach()
            .and_then(|endpoints| endpoints.list_capture_devices().map(|_| endpoints))
            .map_err(|refusal| {
                DeviceBackendArmUnavailableReason::of(format!(
                    "Windows' audio service did not answer: {}",
                    refusal.words
                ))
            })?;
        Ok(Self {
            endpoints: Arc::new(endpoints),
        })
    }
}

impl AudioDeviceBackend for WasapiAudioDeviceBackend {
    fn backend_name(&self) -> &'static str {
        "wasapi"
    }

    fn list_capture_devices(&self) -> Result<AudioCaptureDeviceListing> {
        Ok(self.endpoints.list_capture_devices()?)
    }

    fn open_capture_stream(
        &self,
        request: &AudioDeviceStreamRequest,
    ) -> Result<Box<dyn AudioCaptureStream>> {
        Ok(Box::new(WasapiCaptureStream::open(
            &self.endpoints,
            request,
        )?))
    }

    fn open_playback_stream(
        &self,
        request: &AudioDeviceStreamRequest,
    ) -> Result<Box<dyn AudioPlaybackStream>> {
        Ok(Box::new(WasapiPlaybackStream::open(
            &self.endpoints,
            request,
        )?))
    }
}

/// Which way samples travel on a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WasapiStreamDirection {
    Capture,
    Playback,
}

impl WasapiStreamDirection {
    fn as_word(self) -> &'static str {
        match self {
            Self::Capture => "capture",
            Self::Playback => "playback",
        }
    }
}

/// A call Windows refused: why, where its answer names a reason a person can act on, and the
/// words.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WasapiRefusal {
    why: WhyWasapiRefused,
    words: String,
}

/// Why Windows refused an audio call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WhyWasapiRefused {
    /// The device itself refused.
    TheDevice(WhyTheDeviceRefused),
    /// The request cannot be met by any state of the device.
    TheRequest,
    /// Anything else.
    AnotherReason,
}

impl WasapiRefusal {
    fn of_the_device(why: WhyTheDeviceRefused, words: impl Into<String>) -> Self {
        Self {
            why: WhyWasapiRefused::TheDevice(why),
            words: words.into(),
        }
    }

    /// What `error` says about `attempted` on the device called `device_name`.
    fn of_a_call(attempted: &str, device_name: &str, error: &windows::core::Error) -> Self {
        let why = why_windows_refused(error.code());
        let what_to_do = match why {
            WhyWasapiRefused::TheDevice(WhyTheDeviceRefused::NotPermitted) => {
                ". Windows' privacy settings block it: allow desktop apps to use the microphone in \
                 Settings > Privacy > Microphone"
            }
            WhyWasapiRefused::TheDevice(WhyTheDeviceRefused::Busy) => {
                ". Another program holds it for itself alone"
            }
            _ => "",
        };
        Self {
            why,
            words: format!("Windows refused {attempted} '{device_name}': {error}{what_to_do}"),
        }
    }
}

impl From<WasapiRefusal> for crate::core::Error {
    fn from(refusal: WasapiRefusal) -> Self {
        match refusal.why {
            WhyWasapiRefused::TheDevice(why) => DeviceRefusal::new(why, refusal.words).into(),
            WhyWasapiRefused::TheRequest => Self::Configuration(refusal.words),
            WhyWasapiRefused::AnotherReason => Self::Runtime(refusal.words),
        }
    }
}

fn why_windows_refused(code: windows::core::HRESULT) -> WhyWasapiRefused {
    use windows::Win32::Foundation::{E_ACCESSDENIED, ERROR_NOT_FOUND};
    use windows::Win32::Media::Audio::{
        AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_RESOURCES_INVALIDATED,
    };
    match code {
        AUDCLNT_E_DEVICE_INVALIDATED
        | AUDCLNT_E_RESOURCES_INVALIDATED
        | AUDCLNT_E_SERVICE_NOT_RUNNING => {
            WhyWasapiRefused::TheDevice(WhyTheDeviceRefused::Missing)
        }
        code if code == ERROR_NOT_FOUND.to_hresult() => {
            WhyWasapiRefused::TheDevice(WhyTheDeviceRefused::Missing)
        }
        AUDCLNT_E_DEVICE_IN_USE => WhyWasapiRefused::TheDevice(WhyTheDeviceRefused::Busy),
        E_ACCESSDENIED => WhyWasapiRefused::TheDevice(WhyTheDeviceRefused::NotPermitted),
        _ => WhyWasapiRefused::AnotherReason,
    }
}
