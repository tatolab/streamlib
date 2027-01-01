// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Engine-owned multi-step command-buffer recorder.

use std::ffi::c_void;
use std::sync::Arc;

use parking_lot::Mutex;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::rhi::{Texture, VulkanLayout};
use crate::core::{Error, Result};
use crate::vulkan::rhi::command_recording_and_sync::vulkan_queue_submission_completion::HostVulkanSubmissionQueue;
use crate::vulkan::rhi::device::host_waits_on_gpu_work::HostWaitsOnGpuWorkTimed;

use crate::vulkan::rhi::{
    HostVulkanDevice, HostVulkanQueueSubmissionsSnapshot, HostVulkanQueueSubmissionsUsingAResource,
    HostVulkanTimelineSemaphore, PassCountingInItsShader, VulkanAccess, VulkanBufferLike,
    VulkanComputeKernel, VulkanGraphicsKernel, VulkanStage, WhatASubmissionUses,
};

mod command_recorder_acceleration_structure_builds;
mod command_recorder_barrier_batches;
mod command_recorder_barriers_and_layout_transitions;
mod command_recorder_clears;
mod command_recorder_copies;
mod command_recorder_dispatch_and_submission;
mod command_recorder_gpu_timing;
mod command_recorder_mip_chain;
mod command_recorder_offscreen_draw;
mod command_recorder_shader_counts;
mod command_recorder_submission_with_others;
mod command_recorder_work_counts;
mod command_recorder_work_known_while_recording;
mod rhi_command_recorder_handle;
#[cfg(test)]
mod tests;

pub(crate) use command_recorder_acceleration_structure_builds::AccelerationStructureBuildToRecord;
pub(crate) use command_recorder_barrier_batches::one_barrier_over_the_whole_of;
pub(crate) use command_recorder_clears::WholeTextureClearedTo;
pub(crate) use command_recorder_dispatch_and_submission::OffscreenPassOfARecording;
pub(crate) use command_recorder_submission_with_others::{
    ARecordingSubmittedWithOthers, submit_each_recording_with_the_others,
};
pub(crate) use command_recorder_work_counts::{
    DrawsOfAPass, MeshCountedInAPass, NumberToldInAPass, PassesToCount, WhatAPassWasGiven,
};
pub(crate) use command_recorder_work_known_while_recording::WorkKnownWhileRecording;
pub use rhi_command_recorder_handle::RhiCommandRecorder;

/// A kernel a recording recorded, kept by the recorder until the recording's
/// submission has completed: one let go of meanwhile is destroyed only then,
/// by the recorder, never on a thread that would wait for that submission.
enum KernelARecordingRecorded {
    Compute(VulkanComputeKernel),
    Graphics(VulkanGraphicsKernel),
}

impl KernelARecordingRecorded {
    fn submissions_using_it(&self) -> &HostVulkanQueueSubmissionsUsingAResource {
        match self {
            Self::Compute(kernel) => kernel.host_inner().submissions_using_it(),
            Self::Graphics(kernel) => kernel.host_inner().submissions_using_it(),
        }
    }
}

/// A kernel a recording is recording, borrowed until the recorder keeps it.
#[derive(Clone, Copy)]
enum AKernelBeingRecorded<'kernel> {
    Compute(&'kernel VulkanComputeKernel),
    Graphics(&'kernel VulkanGraphicsKernel),
}

impl<'kernel> AKernelBeingRecorded<'kernel> {
    fn submissions_using_it(self) -> &'kernel HostVulkanQueueSubmissionsUsingAResource {
        match self {
            Self::Compute(kernel) => kernel.host_inner().submissions_using_it(),
            Self::Graphics(kernel) => kernel.host_inner().submissions_using_it(),
        }
    }

    fn kept(self) -> KernelARecordingRecorded {
        match self {
            Self::Compute(kernel) => KernelARecordingRecorded::Compute(kernel.clone()),
            Self::Graphics(kernel) => KernelARecordingRecorded::Graphics(kernel.clone()),
        }
    }
}

/// Image-to-buffer / buffer-to-image copy region.
///
/// Wraps the most common shape of `VkBufferImageCopy` — single mip
/// level, single array layer, color aspect, full image — without
/// dragging callers through `vulkanalia` imports. For mip-mapped or
/// multi-layer copies, file a follow-up; today's in-tree call sites
/// (camera readback, cpu-readback adapter, texture readback) all copy
/// a single mip / single layer / color aspect.
#[derive(Clone, Copy, Debug)]
pub struct ImageCopyRegion {
    pub width: u32,
    pub height: u32,
    pub buffer_offset: u64,
    pub buffer_row_length: u32,
    pub buffer_image_height: u32,
    pub mip_level: u32,
    pub array_layer: u32,
}

impl ImageCopyRegion {
    /// Tightly-packed region: buffer rows match image width, no offset,
    /// mip 0 / layer 0 / color aspect.
    pub fn tightly_packed(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            buffer_offset: 0,
            buffer_row_length: width,
            buffer_image_height: height,
            mip_level: 0,
            array_layer: 0,
        }
    }

    fn to_vk(self) -> vk::BufferImageCopy {
        vk::BufferImageCopy::builder()
            .buffer_offset(self.buffer_offset)
            .buffer_row_length(self.buffer_row_length)
            .buffer_image_height(self.buffer_image_height)
            .image_subresource(
                vk::ImageSubresourceLayers::builder()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .mip_level(self.mip_level)
                    .base_array_layer(self.array_layer)
                    .layer_count(1)
                    .build(),
            )
            .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
            .image_extent(vk::Extent3D {
                width: self.width,
                height: self.height,
                depth: 1,
            })
            .build()
    }
}

/// The layout an image comes back to after a transfer: the one it was in,
/// or GENERAL for an image nothing had written, since UNDEFINED is never a
/// barrier target.
fn layout_an_image_rests_in_after_a_transfer(known_layout: VulkanLayout) -> VulkanLayout {
    if known_layout == VulkanLayout::UNDEFINED {
        VulkanLayout::GENERAL
    } else {
        known_layout
    }
}

/// The latest submission a recorder made that it has not yet waited out,
/// and what it is waited out on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubmissionInFlight {
    /// None: the recorder never submitted, its latest submission was waited
    /// out, or a submit failed before the queue took it.
    None,
    /// One that signals the recorder's completion fence.
    SignalingTheFence,
    /// One submitted with others', which signals no fence and is waited out
    /// on the queue completion timeline.
    WaitedOutOnTheQueueCompletionTimeline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecorderState {
    /// No active recording. `begin()` is permitted; `record_*` and
    /// `submit_*` are typed errors.
    Idle,
    /// A recording is in progress. `record_*` and `submit_*` are
    /// permitted; `begin()` is a typed error.
    Recording,
    /// The recording is ended, to be submitted with others' in one queue
    /// submission. `begin()` discards it and starts another; `record_*` and
    /// `submit_*` are typed errors.
    EndedToSubmitWithOthers,
}

/// Engine-owned multi-step command-buffer recorder.
///
/// Owns a long-lived command pool + reset-able primary command buffer
/// for serialized recording, plus an internal completion fence that
/// `Drop` waits on so the command buffer is never freed mid-flight.
///
/// Per-frame use:
/// 1. `begin()` — waits for the prior submission, resets the buffer.
/// 2. `record_image_barrier` / `record_buffer_barrier` /
///    `record_copy_*` / `record_mip_chain_from_its_first_level` /
///    `record_dispatch` — append work.
/// 3. `submit_signaling_timeline(...)` or `submit_and_wait()` —
///    closes the recording, submits, optionally signals an
///    external timeline semaphore at a target value.
///
/// Recording is serial (one recording in flight at a time per
/// recorder handle). For parallel recording, hold one recorder per
/// in-flight slot.
/// Rich data backing a [`RhiCommandRecorder`], reached through the
/// recorder's opaque handle.
pub(crate) struct RhiCommandRecorderInner {
    label: String,
    vulkan_device: Arc<HostVulkanDevice>,
    device: vulkanalia::Device,
    /// The queue the recorder submits to, and its family.
    submission_queue: HostVulkanSubmissionQueue,
    queue_family_index: u32,
    command_pool: vk::CommandPool,
    command_buffer: vk::CommandBuffer,
    /// Signaled on `vkQueueSubmit2` completion and waited on at the
    /// next `begin()`. Tracked together with `submission_in_flight` so
    /// a failed submit (fence stays unsignaled) doesn't deadlock the
    /// next `begin()`'s wait.
    completion_fence: vk::Fence,
    /// Set between a successful `submit_to_queue` and the next `begin()`'s
    /// wait/reset. Initialized to none (no prior submit). A submit call
    /// sets this only AFTER `vkQueueSubmit2` returns success — if any
    /// earlier step (or the submit itself) fails, it stays none and the
    /// next `begin()` skips the fence wait. This is the defensive path for
    /// the fail-then-deadlock failure mode that the bare fence pattern
    /// (`VulkanComputeKernel` / `VulkanGraphicsKernel`) inherits from
    /// raw Vulkan — `DEVICE_LOST` / `OUT_OF_DEVICE_MEMORY` on
    /// `vkQueueSubmit` leaves the fence unsignaled forever.
    submission_in_flight: SubmissionInFlight,
    /// The queue completion timeline value the latest accepted submission
    /// signals.
    latest_submission: HostVulkanQueueSubmissionsSnapshot,
    /// Each kernel the open recording recorded, kept until its submission is
    /// noted on it once the queue takes it.
    kernels_recorded_since_begin: Vec<KernelARecordingRecorded>,
    /// Each kernel the submission in flight recorded, kept until that
    /// submission has completed.
    kernels_kept_until_the_submission_in_flight_completes: Vec<KernelARecordingRecorded>,
    /// Set by [`Self::time_each_recording_on_the_gpu`].
    gpu_timestamps: Option<command_recorder_gpu_timing::RecorderGpuTimestamps>,
    /// Set by [`Self::count_the_work_of_each_pass`].
    work_counts: Option<command_recorder_work_counts::WorkCountsOfARecorder>,
    work_known: command_recorder_work_known_while_recording::WorkKnownOfARecorder,
    state: Mutex<RecorderState>,
}

impl RhiCommandRecorderInner {
    #[tracing::instrument(level = "trace", skip(vulkan_device), fields(label))]
    pub(crate) fn new(vulkan_device: &Arc<HostVulkanDevice>, label: &str) -> Result<Self> {
        Self::submitting_to(
            vulkan_device,
            label,
            HostVulkanSubmissionQueue::Graphics,
            vulkan_device.queue_family_index(),
        )
    }

    /// A recorder that submits to the compute queue; `None` on a device with
    /// no compute queue beside the graphics one.
    pub(crate) fn on_the_compute_queue(
        vulkan_device: &Arc<HostVulkanDevice>,
        label: &str,
    ) -> Option<Result<Self>> {
        let queue_family_index = vulkan_device.compute_queue_family_index()?;
        Some(Self::submitting_to(
            vulkan_device,
            label,
            HostVulkanSubmissionQueue::Compute,
            queue_family_index,
        ))
    }

    fn submitting_to(
        vulkan_device: &Arc<HostVulkanDevice>,
        label: &str,
        submission_queue: HostVulkanSubmissionQueue,
        queue_family_index: u32,
    ) -> Result<Self> {
        let device = vulkan_device.device().clone();

        let pool_info = vk::CommandPoolCreateInfo::builder()
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER)
            .queue_family_index(queue_family_index)
            .build();
        let command_pool =
            unsafe { device.create_command_pool(&pool_info, None) }.map_err(|e| {
                Error::GpuError(format!(
                    "RhiCommandRecorder '{label}': vkCreateCommandPool failed: {e}"
                ))
            })?;

        let alloc_info = vk::CommandBufferAllocateInfo::builder()
            .command_pool(command_pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1)
            .build();
        let buffers = match unsafe { device.allocate_command_buffers(&alloc_info) } {
            Ok(b) => b,
            Err(e) => {
                unsafe { device.destroy_command_pool(command_pool, None) };
                return Err(Error::GpuError(format!(
                    "RhiCommandRecorder '{label}': vkAllocateCommandBuffers failed: {e}"
                )));
            }
        };
        let command_buffer = buffers[0];

        // Starts unsignaled — first `begin()` sees no submission in
        // flight and skips the fence wait.
        let fence_info = vk::FenceCreateInfo::builder()
            .flags(vk::FenceCreateFlags::empty())
            .build();
        let completion_fence = match unsafe { device.create_fence(&fence_info, None) } {
            Ok(f) => f,
            Err(e) => {
                unsafe {
                    device.destroy_command_pool(command_pool, None);
                }
                return Err(Error::GpuError(format!(
                    "RhiCommandRecorder '{label}': vkCreateFence failed: {e}"
                )));
            }
        };

        Ok(Self {
            label: label.to_string(),
            vulkan_device: Arc::clone(vulkan_device),
            device,
            submission_queue,
            queue_family_index,
            command_pool,
            command_buffer,
            completion_fence,
            submission_in_flight: SubmissionInFlight::None,
            latest_submission: HostVulkanQueueSubmissionsSnapshot::default(),
            kernels_recorded_since_begin: Vec::new(),
            kernels_kept_until_the_submission_in_flight_completes: Vec::new(),
            gpu_timestamps: None,
            work_counts: None,
            work_known: Default::default(),
            state: Mutex::new(RecorderState::Idle),
        })
    }

    /// Begin a new recording.
    ///
    /// Waits on the recorder's completion fence (so the prior
    /// submission has drained and the command buffer is safe to
    /// reset), resets the fence, resets the command buffer, and
    /// begins it with `ONE_TIME_SUBMIT`. After this returns, the
    /// recorder accepts `record_*` calls; the next `begin()` is a
    /// typed error until a `submit_*` closes the recording.
    #[tracing::instrument(level = "trace", skip(self), fields(label = %self.label))]
    pub(crate) fn begin(&mut self) -> Result<()> {
        if *self.state.lock() == RecorderState::Recording {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': begin() called while a recording is already in progress",
                self.label
            )));
        }
        if self.submission_in_flight == SubmissionInFlight::WaitedOutOnTheQueueCompletionTimeline {
            self.wait_out_a_submission_made_with_others(format_args!("at begin()"))?;
        }

        let mut state = self.state.lock();
        unsafe {
            if self.submission_in_flight == SubmissionInFlight::SignalingTheFence {
                // Once the submission's completion timeline value is reached its
                // work has retired, and the fence signal that may trail it is no
                // stall on GPU work, so that wait is timed and not counted.
                let already_signaled = self
                    .device
                    .fence_status_unless_lost(self.completion_fence)
                    .is_ok_and(|status| status == vk::SuccessCode::SUCCESS);
                if !already_signaled {
                    let completion_timeline_reached = self
                        .vulkan_device
                        .every_queue_submission_in_snapshot_has_completed(&self.latest_submission)
                        .unwrap_or(false);
                    if completion_timeline_reached {
                        self.device
                            .wait_for_every_fence_timed(&[self.completion_fence], u64::MAX)
                            .map_err(|e| {
                                Error::GpuError(format!(
                                    "RhiCommandRecorder '{}': wait_for_fences at begin(): {e}",
                                    self.label
                                ))
                            })?;
                    } else {
                        self.vulkan_device.wait_for_fences_blocking_counted(
                            &[self.completion_fence],
                            format_args!("RhiCommandRecorder '{}' at begin()", self.label),
                        )?;
                    }
                }
                self.device
                    .reset_fences(&[self.completion_fence])
                    .map_err(|e| {
                        Error::GpuError(format!(
                            "RhiCommandRecorder '{}': reset_fences at begin(): {e}",
                            self.label
                        ))
                    })?;
                self.submission_in_flight = SubmissionInFlight::None;
            }
            self.device
                .reset_command_buffer(self.command_buffer, vk::CommandBufferResetFlags::empty())
                .map_err(|e| {
                    Error::GpuError(format!(
                        "RhiCommandRecorder '{}': reset_command_buffer at begin(): {e}",
                        self.label
                    ))
                })?;
            let begin_info = vk::CommandBufferBeginInfo::builder()
                .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)
                .build();
            self.device
                .begin_command_buffer(self.command_buffer, &begin_info)
                .map_err(|e| {
                    Error::GpuError(format!(
                        "RhiCommandRecorder '{}': begin_command_buffer: {e}",
                        self.label
                    ))
                })?;
        }

        *state = RecorderState::Recording;
        drop(state);
        self.kernels_recorded_since_begin.clear();
        self.kernels_kept_until_the_submission_in_flight_completes
            .clear();
        self.record_the_opening_gpu_timestamp();
        self.open_the_work_counts();
        self.work_known.begin_a_recording();
        Ok(())
    }

    /// Abandon an in-progress recording without submitting: reset the
    /// state machine to [`RecorderState::Idle`] so the next [`Self::begin`]
    /// starts clean. The begun-but-unsubmitted command buffer is discarded at
    /// that `begin()`'s `reset_command_buffer`. Used when a failed record
    /// abandons a recording, so the recorder is reusable next attempt.
    /// Harmless when nothing is recording.
    pub(crate) fn abort_recording(&mut self) {
        *self.state.lock() = RecorderState::Idle;
        self.kernels_recorded_since_begin.clear();
        self.forget_the_gpu_timestamps_of_the_recording();
        self.forget_the_passes_counted_in_the_recording();
    }

    /// Whether the recorder submits to the compute queue.
    pub(crate) fn submits_to_the_compute_queue(&self) -> bool {
        self.submission_queue == HostVulkanSubmissionQueue::Compute
    }

    /// The fence the recorder's submissions signal, read by a test.
    #[cfg(test)]
    pub(crate) fn completion_fence(&self) -> vk::Fence {
        self.completion_fence
    }

    fn expect_recording(&self, op: &'static str) -> Result<()> {
        let state = self.state.lock();
        if *state != RecorderState::Recording {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': {op} called outside an active recording — call begin() first",
                self.label
            )));
        }
        Ok(())
    }
}

impl Drop for RhiCommandRecorderInner {
    fn drop(&mut self) {
        unsafe {
            // Wait only for THIS recorder's own GPU work to drain before
            // freeing its command-buffer / fence. `device_wait_idle()`
            // would serialize the entire device — a classic Vulkan
            // anti-pattern that wedges hot paths whose recorders drop
            // at frame rate (the tone-mapper's `apply_with_layouts`
            // creates a fresh recorder per dispatch). Wait the local
            // fence iff a submission is actually in flight; otherwise
            // the recorder either never submitted (no fence to wait on)
            // or has already waited at `begin()` / `submit_and_wait()`
            // time, and the fence is signaled.
            match self.submission_in_flight {
                SubmissionInFlight::None => {}
                SubmissionInFlight::SignalingTheFence => {
                    let _ = self
                        .device
                        .wait_for_every_fence_timed(&[self.completion_fence], u64::MAX);
                }
                SubmissionInFlight::WaitedOutOnTheQueueCompletionTimeline => {
                    let _ = self
                        .vulkan_device
                        .wait_for_every_queue_submission_in_snapshot(
                            &self.latest_submission,
                            std::time::Duration::MAX,
                        );
                }
            }
            self.device.destroy_fence(self.completion_fence, None);
            self.device.destroy_command_pool(self.command_pool, None);
        }
        self.destroy_the_gpu_timestamps();
        self.destroy_the_work_counts();
    }
}

// The recorder holds Vulkan handles that are guarded by its internal
// fence + state machine; the `Mutex<RecorderState>` serializes state
// transitions across threads. `&mut self` on every public method
// further enforces single-thread use.
unsafe impl Send for RhiCommandRecorderInner {}
unsafe impl Sync for RhiCommandRecorderInner {}

impl std::fmt::Debug for RhiCommandRecorderInner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RhiCommandRecorderInner")
            .field("label", &self.label)
            .field("state", &*self.state.lock())
            .finish()
    }
}
#[cfg(all(test, target_pointer_width = "64"))]
mod layout_tests {
    use super::*;

    #[test]
    fn rhi_command_recorder_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<RhiCommandRecorder>();
    }

    /// `RhiCommandRecorder` is intentionally NOT `Clone` — recording
    /// state doesn't survive duplication. Marker test for `cargo test`
    /// discoverability; the type-level absence-of-Clone enforces it.
    #[test]
    fn rhi_command_recorder_is_not_clone_marker() {
        // No-op; the type has no Clone impl.
    }
}
