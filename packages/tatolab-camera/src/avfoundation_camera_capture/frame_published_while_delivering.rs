// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A converted frame is published only while its capture still delivers.

use std::sync::atomic::{AtomicBool, Ordering};

/// Why a frame the camera delivered was not published.
#[derive(Debug, PartialEq)]
pub(super) enum NoFramePublished {
    /// The capture stopped while the frame was converted.
    TheCaptureStopped,
    Refused(String),
}

impl From<String> for NoFramePublished {
    fn from(refusal: String) -> Self {
        Self::Refused(refusal)
    }
}

impl From<&str> for NoFramePublished {
    fn from(refusal: &str) -> Self {
        Self::Refused(refusal.to_string())
    }
}

/// Run `publish` only while `is_delivering` is set. A frame skipped here is
/// not reported as written, because a written frame advances the project's
/// beat.
pub(super) fn publish_unless_the_capture_stopped(
    is_delivering: &AtomicBool,
    publish: impl FnOnce() -> Result<(), String>,
) -> Result<(), NoFramePublished> {
    if !is_delivering.load(Ordering::Acquire) {
        return Err(NoFramePublished::TheCaptureStopped);
    }
    Ok(publish()?)
}
