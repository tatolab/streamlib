// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tick answered once every value it exports is reserved, before its pass
//! list is recorded and submitted with the rest of its compile: what such a
//! tick may touch, and the frames its answer names.

use std::sync::MutexGuard;
use std::time::Duration;

use super::super::handle_lifecycle::EscalateHandleRegistry;
use super::frame_program_ops::PassListRun;
use super::resources_of_a_list::{FramePickedForAnExport, ResourceDeclared};
use super::what_a_runs_reply_names::{
    ExportedFrameOfATick, exported_frames_of, value_on_the_texture_left_as,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseTextureLayoutAfterTheRun;
use crate::core::context::{
    LoweredPassNamed, PassListBoundForOneSubmission, PassListTimes, PassListToBeSubmitted,
};
use crate::core::rhi::Buffer;

/// What a tick of a retained program resolved to, as far as whether it may be
/// answered at its collection goes.
pub(super) struct TickToAnswerAtItsCollection {
    /// The one-off surfaces its helper named, which it may read or write
    /// through another request as soon as the tick is answered.
    one_offs_named: Vec<String>,
    /// Whether it traces rays through a scene, or builds one's meshes again,
    /// that its helper may place anew as soon as the tick is answered.
    traces_or_builds_a_scene: bool,
}

impl TickToAnswerAtItsCollection {
    /// The tick of `passes` over `resources`; `None` for one always answered
    /// after its submit: off Linux, whose helpers are told a write is done by
    /// the engine's own wait; one copying out of a pixel buffer, whose write
    /// through its helper's own mapping waits only for what was submitted; and
    /// one writing a storage buffer, whose value its answer cannot name.
    pub(super) fn of(
        passes: &[LoweredPassNamed],
        resources: &[ResourceDeclared],
        copies_out_of_a_pixel_buffer: bool,
    ) -> Option<Self> {
        let writes_a_storage_buffer = passes
            .iter()
            .any(|named| named.pass.writes_a_storage_buffer());
        if !cfg!(target_os = "linux") || copies_out_of_a_pixel_buffer || writes_a_storage_buffer {
            return None;
        }
        Some(Self {
            traces_or_builds_a_scene: passes
                .iter()
                .any(|named| named.pass.traces_or_builds_a_scene()),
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

    /// What the tick's answer names, its exported frames taken from
    /// `frames_picked`, each with its reserved value and the layout
    /// `to_be_submitted` will leave it in; `None`, taking none, where the tick
    /// is answered after its submit. `bound` is what its list touches.
    ///
    /// It is answered then where it exports a frame it writes no reserved
    /// value of, or touches a surface a later write may reach before the
    /// submission reads it: a storage buffer being rewritten outside the
    /// engine, or one no value is reserved on, or a one-off with no reserved
    /// value that another process may import. A rewrite begun after this look
    /// waits for the value reserved on the buffer. A one-off no other process
    /// may import, or a scene rays are traced through, is touched by requests
    /// of its helper alone, which `registry` holds back until the tick is
    /// submitted.
    pub(super) fn answered_once_reserved<'registry>(
        &self,
        registry: &'registry EscalateHandleRegistry,
        to_be_submitted: &PassListToBeSubmitted<'_>,
        bound: &PassListBoundForOneSubmission,
        frames_picked: &mut Vec<FramePickedForAnExport>,
    ) -> Option<AnsweredOnceReserved<'registry>> {
        let textures_left = &bound.textures_left_in_a_layout_to_publish();
        let value_reserved_for = |surface_id: &str| {
            value_on_the_texture_left_as(surface_id, textures_left, |registration| {
                to_be_submitted.completion_value_reserved_for(registration)
            })
        };
        let its_rewrite_waits_for_the_tick = |buffer: &Buffer| {
            to_be_submitted.a_value_is_reserved_on_the_storage_buffer(buffer)
                && !buffer
                    .host_inner()
                    .batches_and_rewrites()
                    .is_being_rewritten()
        };
        let every_export_has_its_value = frames_picked
            .iter()
            .all(|picked| value_reserved_for(&picked.published.published_frame_id).is_some());
        if !every_export_has_its_value
            || !bound
                .storage_buffers_bound_with_their_surface_ids()
                .all(|(_, buffer)| its_rewrite_waits_for_the_tick(buffer))
        {
            return None;
        }
        let mut one_offs_with_no_value = bound
            .textures_bound_with_their_surface_ids()
            .filter(|(surface_id, registration)| {
                self.one_offs_named.iter().any(|named| named == surface_id)
                    && to_be_submitted
                        .completion_value_reserved_for(registration)
                        .is_none()
            })
            .map(|(_, registration)| registration)
            .peekable();
        let touches_one_with_no_value = one_offs_with_no_value.peek().is_some();
        if one_offs_with_no_value.any(|registration| registration.may_cross_a_process()) {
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
        Some(AnsweredOnceReserved {
            exported_frames: exported_frames_of(
                std::mem::take(frames_picked),
                &layouts_left,
                value_reserved_for,
            ),
            one_offs_held: (touches_one_with_no_value || self.traces_or_builds_a_scene).then(
                || {
                    registry
                        .frame_programs_of_the_helper()
                        .hold_the_one_offs_until_the_tick_is_submitted()
                },
            ),
        })
    }
}

/// What a tick answered at its collection is answered with, and holds until
/// it is submitted.
pub(super) struct AnsweredOnceReserved<'registry> {
    pub(super) exported_frames: Vec<ExportedFrameOfATick>,
    /// Holds the helper's other requests back from its one-offs, for a tick
    /// that touches one it reserved no value on.
    pub(super) one_offs_held: Option<MutexGuard<'registry, ()>>,
}

impl PassListRun {
    /// The run a tick answered at its collection will be, as its answer names
    /// it: `cpu_time_so_far` from the start of its preparation, and no wait on
    /// the GPU.
    pub(super) fn answered_at_its_collection(
        batch_number: u64,
        exported_frames: Vec<ExportedFrameOfATick>,
        passes_run: &[Option<usize>],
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
