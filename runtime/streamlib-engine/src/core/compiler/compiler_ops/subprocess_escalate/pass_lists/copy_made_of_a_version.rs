// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The copy a tick made of a version of an imported frame no pass can sample,
//! which the later ticks naming the same version sample too. A 60 Hz composite
//! over a 15 Hz pixel buffer copies each picture once, not four times. A
//! version's pixels are written before it is handed on, so its copy holds for
//! as long as its reader names it, unless the GPU writes the frame again.

use std::sync::{Arc, Mutex, PoisonError};

use super::imported_versions_leased::latest_write_of_the_frame;
use crate::core::context::GpuContext;

/// What a texture a frame was copied into holds: the texture, and the latest
/// write of the frame the copy followed.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct CopyHoldingAVersion {
    texture_surface_id: String,
    latest_write_of_the_frame: Option<u64>,
}

impl CopyHoldingAVersion {
    /// What a copy of the frame `frame_surface_id` into `texture_surface_id`,
    /// made now, holds.
    pub(super) fn of(
        host_gpu_context: &GpuContext,
        frame_surface_id: &str,
        texture_surface_id: &str,
    ) -> Self {
        Self {
            texture_surface_id: texture_surface_id.to_owned(),
            latest_write_of_the_frame: latest_write_of_the_frame(
                host_gpu_context,
                frame_surface_id,
            )
            .map(|write| write.value),
        }
    }
}

/// The copy last made of one version, by a tick that was submitted; none until
/// one was. A version claimed again is copied again.
#[derive(Clone, Default)]
pub(in super::super) struct CopyMadeOfAVersion(Arc<Mutex<Option<CopyHoldingAVersion>>>);

impl CopyMadeOfAVersion {
    /// Whether the copy last made still is what a copy made now would be.
    pub(super) fn is(&self, holds_now: &CopyHoldingAVersion) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            == Some(holds_now)
    }

    /// Note a copy a tick made, once that tick was submitted.
    pub(super) fn note(&self, made: CopyHoldingAVersion) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(made);
    }
}
