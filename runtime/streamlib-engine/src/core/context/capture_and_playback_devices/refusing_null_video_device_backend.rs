// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The video device seam's floor on a platform no capture arm serves.

use crate::core::context::capture_and_playback_devices::video_device_backend::{
    VideoCaptureDevice, VideoCaptureStream, VideoDeviceBackend, VideoDeviceStreamRequest,
};
use crate::core::{Error, Result};

/// A backend that lists no devices, or on Windows refuses to list the ones it cannot see, and
/// refuses every open by name.
///
/// There is no null camera the way there is a silent microphone: a graph that
/// asked for a camera and got blank frames would look healthy while showing
/// nothing, so the refusal is the answer.
pub(crate) struct RefusingNullVideoDeviceBackend;

impl VideoDeviceBackend for RefusingNullVideoDeviceBackend {
    fn backend_name(&self) -> &'static str {
        "refusing-null"
    }

    fn list_capture_devices(&self) -> Result<Vec<VideoCaptureDevice>> {
        if cfg!(windows) {
            return Err(refusal_for_a_platform_no_capture_arm_serves(None));
        }
        Ok(Vec::new())
    }

    fn open_capture_stream(
        &self,
        request: &VideoDeviceStreamRequest,
    ) -> Result<Box<dyn VideoCaptureStream>> {
        Err(refusal_for_a_platform_no_capture_arm_serves(
            request.device_id.as_deref(),
        ))
    }
}

fn refusal_for_a_platform_no_capture_arm_serves(device_id: Option<&str>) -> Error {
    let named_device = device_id
        .map(|device_id| format!(" — '{device_id}' cannot be opened"))
        .unwrap_or_default();
    Error::Configuration(format!(
        "No camera capture backend serves {}{named_device}: camera capture runs on Linux \
         (V4L2) and macOS (AVFoundation). Use TestPatternSource to run without a camera.",
        crate::platform::name()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    #[test]
    fn the_refusing_backend_lists_no_devices() {
        assert!(
            RefusingNullVideoDeviceBackend
                .list_capture_devices()
                .expect("listing nothing is not a failure")
                .is_empty()
        );
    }

    #[test]
    fn a_named_device_is_refused_naming_it_and_the_way_to_run_without_one() {
        let refusal =
            refusal_for_a_platform_no_capture_arm_serves(Some("FaceTime HD Camera")).to_string();
        assert!(refusal.contains("'FaceTime HD Camera'"), "{refusal}");
        assert!(refusal.contains("TestPatternSource"), "{refusal}");
    }

    #[test]
    fn the_default_device_is_refused_naming_the_platform() {
        let refusal = refusal_for_a_platform_no_capture_arm_serves(None).to_string();
        assert!(refusal.contains(crate::platform::name()), "{refusal}");
    }
}
