// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Pass lists of dispatches and copies alone, run on the compute queue beside
//! what the graphics queue is drawing, each once the submissions that used
//! what it uses have completed.

use super::pass_lowering::{BoundResource, LoweredPass, LoweredPassNamed};
use super::*;
use crate::core::performance_recording::GraphicsWorkToCount;
use crate::vulkan::rhi::{
    HostVulkanQueueSubmissionsSnapshot, PassesToCount, RewritesHeldBackWhileSubmitting,
    RhiCommandRecorder,
};

/// Recorders built for batches of passes and not in use by one, by the queue
/// each submits to.
#[derive(Default)]
pub(super) struct IdlePassListRecorders {
    on_the_graphics_queue: parking_lot::Mutex<Vec<RhiCommandRecorder>>,
    on_the_compute_queue: parking_lot::Mutex<Vec<RhiCommandRecorder>>,
}

impl IdlePassListRecorders {
    fn hand_back(&self, recorder: RhiCommandRecorder) {
        let idle = if recorder.host_inner().submits_to_the_compute_queue() {
            &self.on_the_compute_queue
        } else {
            &self.on_the_graphics_queue
        };
        idle.lock().push(recorder);
    }
}

impl GpuContext {
    /// A pass list recorder whose submission has completed, from the pool, or
    /// a new one, timing its recording and each pass of `passes` timed on its
    /// own on the GPU, and counting `graphics_work` of each.
    /// It submits to the graphics queue.
    pub(super) fn an_idle_pass_list_recorder_for(
        &self,
        passes: &[LoweredPassNamed],
        graphics_work: GraphicsWorkToCount,
    ) -> Result<RhiCommandRecorder> {
        let idle = self
            .idle_pass_list_recorders
            .on_the_graphics_queue
            .lock()
            .pop();
        let recorder = match idle {
            Some(recorder) => recorder,
            None => self.create_command_recorder("pass_list")?,
        };
        Ok(Self::measuring_each_pass_timed_on_its_own(
            recorder,
            passes,
            graphics_work,
        ))
    }

    /// [`Self::an_idle_pass_list_recorder_for`] of a list submitted alone: one
    /// submitting to the compute queue, where the device has one and the list
    /// can run on it.
    pub(super) fn an_idle_recorder_for_a_pass_list_submitted_alone(
        &self,
        passes: &[LoweredPassNamed],
        graphics_work: GraphicsWorkToCount,
    ) -> Result<RhiCommandRecorder> {
        let vulkan_device = &self.device.inner;
        if !vulkan_device.queues_share_the_resources_both_use()
            || !runs_on_the_compute_queue(passes)
        {
            return self.an_idle_pass_list_recorder_for(passes, graphics_work);
        }
        let idle = self
            .idle_pass_list_recorders
            .on_the_compute_queue
            .lock()
            .pop();
        let recorder = match idle {
            Some(recorder) => recorder,
            None => match RhiCommandRecorder::on_the_compute_queue(
                vulkan_device,
                "pass_list_on_the_compute_queue",
            ) {
                Some(recorder) => recorder?,
                None => return self.an_idle_pass_list_recorder_for(passes, graphics_work),
            },
        };
        Ok(Self::measuring_each_pass_timed_on_its_own(
            recorder,
            passes,
            graphics_work,
        ))
    }

    /// `recorder`, timing its recording and each pass of `passes` timed on its own
    /// on the GPU, and counting `graphics_work` of each.
    fn measuring_each_pass_timed_on_its_own(
        mut recorder: RhiCommandRecorder,
        passes: &[LoweredPassNamed],
        graphics_work: GraphicsWorkToCount,
    ) -> RhiCommandRecorder {
        let timed_passes = passes
            .iter()
            .filter(|named| named.pass.is_timed_on_its_own())
            .count() as u32;
        if let Err(no_room) = recorder.time_each_recording_on_the_gpu(timed_passes) {
            tracing::warn!(%no_room, "a list's passes past the room there is go untimed");
        }
        let to_count = graphics_work.each_pass.then(|| PassesToCount {
            passes: timed_passes,
            parts: passes
                .iter()
                .filter(|named| named.pass.is_timed_on_its_own())
                .map(|named| match &named.pass {
                    LoweredPass::Raster(raster) => raster.draw_bindings.parts_counted_apart(),
                    _ => 1,
                })
                .sum(),
            adds_up_what_shaders_tell: graphics_work.shader_numbers,
        });
        if let Err(no_room) = recorder
            .host_inner_mut()
            .count_the_work_of_each_pass(to_count)
        {
            tracing::warn!(%no_room, "a recording lacks what the passes of a list did");
        }
        recorder
    }

    /// Hand `recorder`, which submitted nothing since its last submission
    /// completed, back to the pool, with what it recorded for that abandoned.
    pub(super) fn hand_a_pass_list_recorder_that_submitted_nothing_back(
        &self,
        mut recorder: RhiCommandRecorder,
    ) {
        recorder.abort_recording();
        self.idle_pass_list_recorders.hand_back(recorder);
    }

    /// Hand `recorder`, whose submission has completed, back to the pool,
    /// letting go of the kernels that submission recorded, so an idle recorder
    /// keeps none alive.
    pub(super) fn hand_a_pass_list_recorder_whose_submission_completed_back(
        &self,
        mut recorder: RhiCommandRecorder,
    ) {
        recorder
            .host_inner_mut()
            .let_go_of_the_kernels_its_submission_recorded_once_it_completed();
        self.idle_pass_list_recorders.hand_back(recorder);
    }
}

/// Whether the compute queue can run `passes`: dispatches and copies alone,
/// over images and tensors both queues share, whose uses are noted on them. An
/// acceleration structure belongs to the graphics queue, which built it, so a
/// dispatch tracing rays through one runs there.
fn runs_on_the_compute_queue(passes: &[LoweredPassNamed]) -> bool {
    passes.iter().all(|named| {
        matches!(named.pass, LoweredPass::Compute(_) | LoweredPass::Copy(_))
            && !named.pass.traces_or_builds_a_scene()
            && named.accesses.iter().all(|access| match access.resource() {
                BoundResource::Texture(registration) => registration
                    .texture()
                    .vulkan_inner()
                    .is_shared_between_queue_families(),
                BoundResource::StorageBuffer(buffer) => {
                    matches!(named.pass, LoweredPass::Compute(_))
                        && buffer.may_cross_a_process()
                        && buffer.host_inner().is_shared_between_queue_families()
                }
                BoundResource::GeometryBuffer(_)
                | BoundResource::PixelBuffer(_)
                | BoundResource::AccelerationStructure(_) => false,
            })
    })
}

/// The pass lists that used what `passes` use, on every queue, the tensors
/// among it read through `rewrites_held_back`, which holds each of them.
pub(super) fn submissions_that_used_what_these_use(
    passes: &[LoweredPassNamed],
    rewrites_held_back: &RewritesHeldBackWhileSubmitting<'_>,
) -> HostVulkanQueueSubmissionsSnapshot {
    let used_the_tensors = rewrites_held_back
        .batches_binding_them()
        .map(|batches| *batches.vulkan_queue_submissions())
        .unwrap_or_default();
    passes
        .iter()
        .flat_map(|named| &named.accesses)
        .filter_map(|access| match access.resource() {
            BoundResource::Texture(registration) => Some(
                registration
                    .texture()
                    .vulkan_inner()
                    .pass_lists_using_it()
                    .every_submission_using_it(),
            ),
            BoundResource::StorageBuffer(_)
            | BoundResource::GeometryBuffer(_)
            | BoundResource::PixelBuffer(_)
            | BoundResource::AccelerationStructure(_) => None,
        })
        .fold(used_the_tensors, |all, one| all.covering_both(&one))
}
