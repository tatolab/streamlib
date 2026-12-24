// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the texture an import's frames are copied into holds, for frames no
//! pass can sample as they are. A tick naming the frame the texture already
//! holds, brought by the same message, samples it without copying again: a 60 Hz
//! composite over a 15 Hz pixel buffer copies each picture once, not four times.
//! A producer may write a pixel buffer again in place and send it again, under
//! the same surface id, so the message tells its pictures apart. A frame no
//! message brought, as one the helper writes itself, is copied every tick.

use std::num::NonZeroU64;
use std::sync::{Arc, Mutex, PoisonError};

use super::imported_versions_leased::latest_write_of_the_frame;
use super::resources_of_a_list::FrameCopiedToBeSampled;
use crate::core::context::GpuContext;

/// A frame copied into a texture, after the latest write of the frame.
#[derive(PartialEq, Eq)]
pub(super) struct FrameCopied {
    frame_surface_id: String,
    /// The number of the message that brought it; `None` where none did.
    brought_by_message: Option<NonZeroU64>,
    latest_write_of_the_frame: Option<u64>,
    /// How many times the helper had written a frame a message brought it, and
    /// handed out a pixel buffer as a raw handle: any of them may be this frame.
    writes_of_brought_frames: u64,
    raw_handles_handed_out: u64,
    texture_surface_id: String,
}

impl FrameCopied {
    /// `copied` as its copy made now holds it.
    pub(super) fn now(
        host_gpu_context: &GpuContext,
        copied: &FrameCopiedToBeSampled,
        raw_handles_handed_out: u64,
    ) -> Self {
        let latest_write = latest_write_of_the_frame(host_gpu_context, &copied.frame_surface_id);
        Self {
            frame_surface_id: copied.frame_surface_id.clone(),
            brought_by_message: NonZeroU64::new(copied.brought_by_message),
            latest_write_of_the_frame: latest_write.map(|write| write.value),
            writes_of_brought_frames: copied.writes_of_brought_frames,
            raw_handles_handed_out,
            texture_surface_id: copied.texture_surface_id.clone(),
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
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        frame.brought_by_message.is_some() && held.as_ref() == Some(frame)
    }

    /// Note `copied`, once the tick copying it was submitted.
    pub(super) fn note(&self, copied: FrameCopied) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(copied);
    }
}
