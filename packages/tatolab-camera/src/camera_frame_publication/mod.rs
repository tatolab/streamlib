// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What every capture backend publishes its frames through: the node output
//! pool they are converted into, the log target, and the counts of them, shown
//! as the node runs and in the log.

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

/// The blocks each picture is timed in, in the order they come.
pub(crate) const TAKE_FROM_THE_CAMERA: &str = "take from the camera";
pub(crate) const CONVERT: &str = "convert";
pub(crate) const SEND: &str = "send";

const PICTURES_CAPTURED: &str = "pictures captured";
const PICTURES_SENT: &str = "pictures sent";
const PICTURES_NOT_SENT: &str = "pictures not sent";
const CAPTURE_TO_SENDING_MS: &str = "capture to sending, ms";

/// How a capture knows of the pictures its camera lost, which names the figure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HowLostPicturesAreKnown {
    /// The camera's driver numbers each it captures.
    #[cfg(target_os = "linux")]
    NumberedByTheDriver,
    /// The time between two delivered is measured.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    EstimatedFromTheirTimes,
}

impl HowLostPicturesAreKnown {
    fn figure(self) -> &'static str {
        match self {
            #[cfg(target_os = "linux")]
            Self::NumberedByTheDriver => "pictures lost by the camera",
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Self::EstimatedFromTheirTimes => "pictures lost by the camera, estimated",
        }
    }
}

/// The frames a capture was delivered, published and dropped, shown and logged as it runs.
#[derive(Debug)]
pub(crate) struct FramesOfACapture {
    how_lost_pictures_are_known: HowLostPicturesAreKnown,
    lost_by_the_camera: FramesPassedOverInASequence,
    frames_captured: u64,
    frames_published: u64,
    frames_refused: u64,
    window: CaptureLoopReportingWindow,
    first_frame_logged: bool,
    /// Logged once while it repeats.
    last_refusal_logged: Option<String>,
}

impl FramesOfACapture {
    /// Name every count at once, so a capture nothing goes wrong with reads zero, not nothing.
    pub(crate) fn counted_from_zero(
        module_host: &ModuleHost,
        how_lost_pictures_are_known: HowLostPicturesAreKnown,
    ) -> Self {
        for count in [
            PICTURES_CAPTURED,
            PICTURES_SENT,
            PICTURES_NOT_SENT,
            how_lost_pictures_are_known.figure(),
        ] {
            module_host.report_value(count, 0.0);
        }
        Self {
            how_lost_pictures_are_known,
            lost_by_the_camera: FramesPassedOverInASequence::default(),
            frames_captured: 0,
            frames_published: 0,
            frames_refused: 0,
            window: CaptureLoopReportingWindow::default(),
            first_frame_logged: false,
            last_refusal_logged: None,
        }
    }

    /// Count a frame the camera delivered, frame `place` of its own sequence, and those it lost
    /// before it.
    pub(crate) fn count_a_captured_frame(&mut self, module_host: &ModuleHost, place: u64) {
        self.frames_captured += 1;
        module_host.report_value(PICTURES_CAPTURED, self.frames_captured as f64);
        if let Some(lost_in_all) = self
            .lost_by_the_camera
            .passed_over_in_all_if_more_before(place)
        {
            module_host.report_value(
                self.how_lost_pictures_are_known.figure(),
                lost_in_all as f64,
            );
        }
    }

    /// Count a frame published just now, captured at `timestamp`.
    pub(crate) fn count_a_published_frame(
        &mut self,
        module_host: &ModuleHost,
        timestamp: ResolvedCaptureTimestamp,
    ) {
        let capture_to_publish_ns = monotonic_now_ns() - timestamp.timestamp_ns();
        self.window.frames_published += 1;
        self.window
            .capture_to_publish_ns
            .push(capture_to_publish_ns);
        self.frames_published += 1;
        module_host.report_value(PICTURES_SENT, self.frames_published as f64);
        module_host.report_value(
            CAPTURE_TO_SENDING_MS,
            capture_to_publish_ns as f64 / 1_000_000.0,
        );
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
        self.frames_refused += 1;
        module_host.report_value(PICTURES_NOT_SENT, self.frames_refused as f64);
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

/// The frames a sequence of numbers passed over between those delivered.
#[derive(Debug, Default)]
struct FramesPassedOverInASequence {
    next_place: Option<u64>,
    passed_over: u64,
}

impl FramesPassedOverInASequence {
    /// Note the frame delivered at `place`. Answers how many were passed over in all, when some
    /// were just before it. A sequence that begins again passes over none.
    fn passed_over_in_all_if_more_before(&mut self, place: u64) -> Option<u64> {
        let expected = self.next_place.replace(place + 1);
        let passed_over = place.saturating_sub(expected?);
        self.passed_over += passed_over;
        (passed_over > 0).then_some(self.passed_over)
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

#[cfg(test)]
mod tests;
