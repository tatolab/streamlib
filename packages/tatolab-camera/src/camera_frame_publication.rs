// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What every capture backend publishes its frames through: the node output
//! pool they are converted into, the log target, and the counts a reporting
//! window keeps.

use std::fmt;

use pyo3::exceptions::PyOSError;
use pyo3::prelude::*;
use tatolab_module_sdk::{
    ModuleHost, ModuleHostLogLevel, ModuleHostWhyTheDeviceRefused, raised_as_a_device_refusal,
};

use crate::capture_timestamp::{ResolvedCaptureTimestamp, monotonic_now_ns};

/// The node output pool the converted frames rotate through.
pub(crate) const CONVERTED_FRAME_POOL_KEY: &str = "camera_converted_frames";
pub(crate) const CONVERTED_FRAME_TEXTURE_FORMAT: &str = "rgba8_unorm";
pub(crate) const CONVERTED_FRAME_TEXTURE_USAGE: [&str; 2] = ["storage_binding", "texture_binding"];

/// Frames between two reports of the capture loop's counts and latency.
const FRAMES_BETWEEN_REPORTS: u64 = 600;

/// The log target this module's records carry.
pub(crate) const CAMERA_LOG_TARGET: &str = "tatolab_camera";

/// What the node's records about its camera name it as.
pub(crate) const CAMERA_SOURCE: &str = "CameraSource";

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

impl From<CameraCaptureRefusal> for PyErr {
    /// The camera's own refusal as `tatolab.sdk.DeviceRefused`, so the node shows the
    /// camera's kind; any other refusal as an `OSError`.
    fn from(refusal: CameraCaptureRefusal) -> Self {
        match refusal.why_the_camera_refused {
            Some(why) => raised_as_a_device_refusal(why, refusal.words),
            None => PyOSError::new_err(refusal.words),
        }
    }
}

/// The frames a capture published and dropped, logged as it runs.
#[derive(Debug, Default)]
pub(crate) struct FramesReportedToTheLog {
    window: CaptureLoopReportingWindow,
    first_frame_logged: bool,
    /// Logged once while it repeats.
    last_refusal_logged: Option<String>,
}

impl FramesReportedToTheLog {
    /// Count a frame published just now, captured at `timestamp`.
    pub(crate) fn count_a_published_frame(
        &mut self,
        module_host: &ModuleHost,
        timestamp: ResolvedCaptureTimestamp,
    ) {
        self.window.frames_published += 1;
        self.window
            .capture_to_publish_ns
            .push(monotonic_now_ns() - timestamp.timestamp_ns());
        if !self.first_frame_logged {
            self.first_frame_logged = true;
            module_host.log(
                ModuleHostLogLevel::Info,
                CAMERA_LOG_TARGET,
                &format!("first frame published (timestamp {timestamp:?})"),
            );
        }
        self.log_a_full_window(module_host);
    }

    /// Count a frame that `refusal` kept from being published.
    pub(crate) fn count_a_refused_frame(&mut self, module_host: &ModuleHost, refusal: &str) {
        if self.last_refusal_logged.as_deref() != Some(refusal) {
            module_host.log(
                ModuleHostLogLevel::Warn,
                CAMERA_LOG_TARGET,
                &format!("dropping a frame: {refusal}"),
            );
            self.last_refusal_logged = Some(refusal.to_owned());
        }
        self.count_a_dropped_frame(module_host);
    }

    /// Count a frame dropped before it reached the capture.
    pub(crate) fn count_a_dropped_frame(&mut self, module_host: &ModuleHost) {
        self.window.frames_dropped += 1;
        self.log_a_full_window(module_host);
    }

    fn log_a_full_window(&mut self, module_host: &ModuleHost) {
        if self.window.frames_published + self.window.frames_dropped >= FRAMES_BETWEEN_REPORTS {
            module_host.log(
                ModuleHostLogLevel::Info,
                CAMERA_LOG_TARGET,
                &self.window.summary(),
            );
            self.window = CaptureLoopReportingWindow::default();
        }
    }
}

/// The counts and the capture-to-publish latency one reporting window saw.
#[derive(Debug, Default)]
struct CaptureLoopReportingWindow {
    frames_published: u64,
    frames_dropped: u64,
    capture_to_publish_ns: Vec<i64>,
}

impl CaptureLoopReportingWindow {
    fn summary(&mut self) -> String {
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
