// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The video device seam on Windows, which opens no camera yet.

use crate::core::context::{
    VideoCaptureDevice, VideoCaptureStream, VideoDeviceBackend, VideoDeviceStreamRequest,
};
use crate::core::{Error, Result};

/// A backend that refuses to list cameras and refuses every open, by name.
pub(crate) struct RefusingVideoDeviceBackend;

impl VideoDeviceBackend for RefusingVideoDeviceBackend {
    fn backend_name(&self) -> &'static str {
        "windows-refusing"
    }

    fn list_capture_devices(&self) -> Result<Vec<VideoCaptureDevice>> {
        Err(Error::NotSupported(
            "listing cameras is not supported on Windows yet".to_owned(),
        ))
    }

    fn open_capture_stream(
        &self,
        request: &VideoDeviceStreamRequest,
    ) -> Result<Box<dyn VideoCaptureStream>> {
        let named_device = request
            .device_id
            .as_deref()
            .map(|device_id| format!(" — '{device_id}' cannot be opened"))
            .unwrap_or_default();
        Err(Error::NotSupported(format!(
            "camera capture is not supported on Windows yet{named_device}. Use TestPatternSource \
             to run without a camera."
        )))
    }
}
