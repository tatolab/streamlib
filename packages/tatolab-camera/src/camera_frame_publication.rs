// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What every capture backend publishes its frames through: the node output
//! pool they are converted into, the log target, the counts a reporting
//! window keeps, and the end of the value a camera that stops serving ends.

use std::fmt;

use pyo3::exceptions::PyOSError;
use pyo3::prelude::*;
use tatolab_module_sdk::{
    ModuleHost, ModuleHostComputedValueEnd, ModuleHostDeviceStoppedServing, ModuleHostLogLevel,
    ModuleHostWhyTheDeviceRefused, raised_as_a_device_refusal,
};

/// The node output pool the converted frames rotate through.
pub(crate) const CONVERTED_FRAME_POOL_KEY: &str = "camera_converted_frames";
pub(crate) const CONVERTED_FRAME_TEXTURE_FORMAT: &str = "rgba8_unorm";
pub(crate) const CONVERTED_FRAME_TEXTURE_USAGE: [&str; 2] = ["storage_binding", "texture_binding"];

/// Frames between two reports of the capture loop's counts and latency.
pub(crate) const FRAMES_BETWEEN_REPORTS: u64 = 600;

/// The log target this module's records carry.
pub(crate) const CAMERA_LOG_TARGET: &str = "tatolab_camera";

/// Why a camera could not be opened, or why its capture ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraCaptureRefusal {
    /// What refused, naming the camera and what to change.
    pub words: String,
    /// Why the camera itself refused, when it did: missing, busy or not permitted. `None` for a
    /// refusal of anything else, such as a format it cannot negotiate.
    pub why_the_camera_refused: Option<ModuleHostWhyTheDeviceRefused>,
}

impl CameraCaptureRefusal {
    /// A refusal in `words` that the camera itself did not make.
    pub fn new(words: impl Into<String>) -> Self {
        Self {
            words: words.into(),
            why_the_camera_refused: None,
        }
    }

    /// The camera's own refusal, for `why`, in `words`.
    pub fn by_the_camera(why: ModuleHostWhyTheDeviceRefused, words: impl Into<String>) -> Self {
        Self {
            words: words.into(),
            why_the_camera_refused: Some(why),
        }
    }
}

impl fmt::Display for CameraCaptureRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.words)
    }
}

impl std::error::Error for CameraCaptureRefusal {}

/// The end of the node's computed value whose build opened a camera: a camera that stops serving
/// the capture ends it, so the node shows the camera's kind and the runtime opens it again.
pub(crate) struct EndOfTheCamerasValue {
    module_host: ModuleHost,
    /// `None` for a camera opened outside a build, which nothing reopens.
    end: Option<ModuleHostComputedValueEnd>,
}

impl EndOfTheCamerasValue {
    /// The end of the value the build running on this thread returns, taken as it opens a camera.
    pub(crate) fn of_the_value_being_built(module_host: &ModuleHost) -> Self {
        Self {
            module_host: module_host.clone(),
            end: module_host.the_end_of_the_value_being_built().ok(),
        }
    }

    /// The camera stopped serving the capture for `why`, in `words`: log it and end the value.
    pub(crate) fn ended_by_the_camera(&self, why: ModuleHostWhyTheDeviceRefused, words: String) {
        self.module_host.log(
            ModuleHostLogLevel::Error,
            CAMERA_LOG_TARGET,
            &format!(
                "the camera stopped serving this node, and the runtime opens it again: {words}"
            ),
        );
        let Some(end) = &self.end else {
            return;
        };
        if let Err(refusal) =
            end.ended_by_its_device(&ModuleHostDeviceStoppedServing { why, words })
        {
            self.module_host.log(
                ModuleHostLogLevel::Error,
                CAMERA_LOG_TARGET,
                &format!("the camera's value could not be ended: {refusal}"),
            );
        }
    }
}

impl From<CameraCaptureRefusal> for PyErr {
    /// The camera's own refusal as `tatolab.stream.DeviceRefused`, so the node shows the
    /// camera's kind; any other refusal as an `OSError`.
    fn from(refusal: CameraCaptureRefusal) -> Self {
        match refusal.why_the_camera_refused {
            Some(why) => raised_as_a_device_refusal(why, refusal.words),
            None => PyOSError::new_err(refusal.words),
        }
    }
}

/// The counts and the capture-to-publish latency one reporting window saw.
#[derive(Debug, Default)]
pub(crate) struct CaptureLoopReportingWindow {
    pub(crate) frames_published: u64,
    pub(crate) frames_dropped: u64,
    pub(crate) capture_to_publish_ns: Vec<i64>,
}

impl CaptureLoopReportingWindow {
    pub(crate) fn summary(&mut self) -> String {
        self.capture_to_publish_ns.sort_unstable();
        let percentile = |fraction: f64| -> f64 {
            if self.capture_to_publish_ns.is_empty() {
                return 0.0;
            }
            let index = ((self.capture_to_publish_ns.len() - 1) as f64 * fraction).round();
            self.capture_to_publish_ns[index as usize] as f64 / 1_000_000.0
        };
        format!(
            "frames_published={} frames_dropped={} capture_to_publish_ms p50={:.2} p95={:.2} \
             p99={:.2}",
            self.frames_published,
            self.frames_dropped,
            percentile(0.5),
            percentile(0.95),
            percentile(0.99)
        )
    }
}
