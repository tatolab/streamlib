// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tick answered once every value it exports is reserved, before its pass
//! list is recorded and submitted with the rest of its compile: what such a
//! tick may touch, and the frames its answer names.

use std::sync::Weak;
use std::time::Duration;

use super::linux_and_macos::PassListRun;
use super::resources_of_a_list::{FramePickedForAnExport, ResourceDeclared};
use super::what_a_runs_reply_names::{ExportedFrameOfATick, exported_frames_of};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseTextureLayoutAfterTheRun;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::HasAReservedWriteSubmitted;
use crate::core::context::{
    LoweredPassNamed, PassListTimes, PassListToBeSubmitted, TextureRegistration,
};

/// What a tick of a retained program resolved to, as far as whether it may be
/// answered at its collection goes.
pub(super) struct TickToAnswerAtItsCollection {
    /// The one-off surfaces its helper named. It may read or write one through
    /// another request as soon as the tick is answered, and only one the tick
    /// writes on a reserved value has such a request wait for the tick.
    one_offs_named: Vec<String>,
}

impl TickToAnswerAtItsCollection {
    /// The tick of `passes` over `resources`; `None` for one always answered
    /// after its submit: off Linux, whose helpers are told a write is done by
    /// the engine's own wait, and one touching a buffer its helper may
    /// rewrite, whose rewrite waits only for what was submitted.
    pub(super) fn of(
        passes: &[LoweredPassNamed],
        resources: &[ResourceDeclared],
        copies_out_of_a_pixel_buffer: bool,
    ) -> Option<Self> {
        let binds_a_storage_buffer = passes
            .iter()
            .any(|named| named.pass.storage_buffers_bound().next().is_some());
        if !cfg!(target_os = "linux") || copies_out_of_a_pixel_buffer || binds_a_storage_buffer {
            return None;
        }
        Some(Self {
            one_offs_named: resources
                .iter()
                .filter_map(|resource| match resource {
                    ResourceDeclared::SurfaceId(surface_id) => Some(surface_id.clone()),
                    ResourceDeclared::Export(..)
                    | ResourceDeclared::Transient { .. }
                    | ResourceDeclared::History(..)
                    | ResourceDeclared::Imported(_) => None,
                })
                .collect(),
        })
    }

    /// The frames the tick's answer names, taken from `frames_picked`, each
    /// with its reserved value and the layout `to_be_submitted` will leave it
    /// in; `None`, taking none, where the tick is answered after its submit:
    /// it exports a frame, or names a one-off, it writes no reserved value of.
    /// `textures_left` are those the list draws, binds or copies into, by
    /// their surface ids.
    pub(super) fn exported_frames_once_reserved(
        &self,
        to_be_submitted: &PassListToBeSubmitted<'_>,
        textures_left: &[(String, TextureRegistration)],
        frames_picked: &mut Vec<FramePickedForAnExport>,
    ) -> Option<Vec<ExportedFrameOfATick>> {
        let value_reserved_for = |surface_id: &str| {
            textures_left
                .iter()
                .filter(|(left, _)| left == surface_id)
                .find_map(|(_, registration)| {
                    to_be_submitted.completion_value_reserved_for(registration)
                })
        };
        let every_value_is_reserved = frames_picked
            .iter()
            .map(|picked| &picked.published.published_frame_id)
            .chain(&self.one_offs_named)
            .all(|surface_id| value_reserved_for(surface_id).is_some());
        if !every_value_is_reserved {
            return None;
        }
        let layouts_left: Vec<EscalateResponseTextureLayoutAfterTheRun> = textures_left
            .iter()
            .filter_map(|(surface_id, registration)| {
                Some(EscalateResponseTextureLayoutAfterTheRun {
                    surface_id: surface_id.clone(),
                    image_layout: to_be_submitted.layout_left(registration)?.0,
                    timeline_value: None,
                })
            })
            .collect();
        Some(exported_frames_of(
            std::mem::take(frames_picked),
            &layouts_left,
            value_reserved_for,
        ))
    }
}

impl PassListRun {
    /// The run a tick answered at its collection will be, as its answer names
    /// it: `cpu_time_so_far` from the start of its preparation, and no wait on
    /// the GPU.
    pub(super) fn answered_at_its_collection(
        batch_number: u64,
        exported_frames: Vec<ExportedFrameOfATick>,
        passes_run: &[usize],
        binding_resolution: Duration,
        cpu_time_so_far: Duration,
    ) -> Self {
        Self {
            texture_layouts_after_the_run: Vec::new(),
            exported_frames,
            binding_resolution,
            times: PassListTimes {
                cpu_time_until_the_submit: cpu_time_so_far,
                gpu_wait: Duration::ZERO,
                blocked_on_the_gpu: Duration::ZERO,
            },
            batch_number,
            passes_run: passes_run.to_vec(),
            answered_at_its_submit: true,
            pixel_buffers_read_after_the_reply: Vec::new(),
            tensor_completions_after_the_run: Vec::new(),
        }
    }
}

/// A compile no reader outside it has submitted sooner: it is submitted once
/// each of its members handed its list in, or its cutoff passed.
enum SubmittedInItsOwnTime {}

impl HasAReservedWriteSubmitted for SubmittedInItsOwnTime {
    fn have_the_reserved_write_submitted_now(&self) {
        match *self {}
    }
}

/// What submits the reserved writes of a tick answered at its collection.
pub(super) fn submitted_in_its_own_time() -> Weak<dyn HasAReservedWriteSubmitted> {
    Weak::<SubmittedInItsOwnTime>::new()
}
