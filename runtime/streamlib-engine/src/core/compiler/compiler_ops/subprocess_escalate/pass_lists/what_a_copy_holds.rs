// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the texture an import's frames are copied into holds, for frames no
//! pass can sample as they are. A tick naming the version the texture already
//! holds samples it without copying again: a 60 Hz composite over a 15 Hz pixel
//! buffer copies each picture once, not four times. A version's pixels are
//! written before it is handed on, so its copy holds unless the GPU writes the
//! frame again.

use std::sync::{Arc, Mutex, PoisonError};

use super::imported_versions_leased::latest_write_of_the_frame;
use crate::core::context::GpuContext;

/// A version of a frame copied into a texture, after the latest write of the
/// frame.
#[derive(PartialEq, Eq)]
pub(super) struct FrameCopied {
    /// Of one version alone: a slot handed out again names another.
    frame_surface_id: String,
    latest_write_of_the_frame: Option<u64>,
    texture_surface_id: String,
}

impl FrameCopied {
    /// The frame `frame_surface_id` as a copy into `texture_surface_id` made
    /// now holds it.
    pub(super) fn now(
        host_gpu_context: &GpuContext,
        frame_surface_id: &str,
        texture_surface_id: &str,
    ) -> Self {
        Self {
            frame_surface_id: frame_surface_id.to_owned(),
            latest_write_of_the_frame: latest_write_of_the_frame(
                host_gpu_context,
                frame_surface_id,
            )
            .map(|write| write.value),
            texture_surface_id: texture_surface_id.to_owned(),
        }
    }
}

/// The frame last copied into the texture of one import, by a tick that was
/// submitted; none until one was.
#[derive(Clone, Default)]
pub(in super::super) struct WhatACopyHolds(Arc<Mutex<Option<FrameCopied>>>);

impl WhatACopyHolds {
    /// Whether the texture holds what copying `frame` would leave in it.
    pub(super) fn is(&self, frame: &FrameCopied) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            == Some(frame)
    }

    /// Note `copied`, once the tick copying it was submitted.
    pub(super) fn note(&self, copied: FrameCopied) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(copied);
    }
}
