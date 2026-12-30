// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Recording, submitting and waiting on a ray-tracing kernel's trace.

use std::sync::atomic::Ordering;

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia::vk::KhrRayTracingPipelineExtensionDeviceCommands as _;

use crate::core::{Error, Result};
use crate::vulkan::rhi::device::host_waits_on_gpu_work::HostWaitsOnGpuWorkTimed;

use crate::vulkan::rhi::{HostVulkanDevice, HostVulkanTimelineSemaphore};

use super::{BindingResource, PendingState, VulkanRayTracingKernelInner};

impl VulkanRayTracingKernelInner {
    /// Run the kernel: write all staged descriptors, record bind+push+
    /// trace_rays, submit to the device queue, and wait on the kernel
    /// fence before returning.
    pub(crate) fn trace_rays(&self, width: u32, height: u32, depth: u32) -> Result<()> {
        self.wait_for_the_trace_submitted()?;
        self.submit_trace_rays(width, height, depth, None, &[])?;
        self.wait_for_the_trace_submitted()
    }

    /// Write all staged descriptors, record bind+push+trace_rays and submit
    /// it to the device queue, GPU-waiting `wait` (`(timeline, value)`) before
    /// it runs where there is one, and signaling each `(timeline, value)` of
    /// `signals` once it has completed, without waiting for it: pair with
    /// [`Self::wait_for_the_trace_submitted`]. The trace submitted before it
    /// MUST have completed, waited for through
    /// [`Self::wait_for_the_trace_submitted`], so this waits on nothing. Each
    /// signal value MUST be strictly greater than its timeline's current
    /// counter and every value already submitted to it.
    pub(crate) fn submit_trace_rays(
        &self,
        width: u32,
        height: u32,
        depth: u32,
        wait: Option<(&HostVulkanTimelineSemaphore, u64)>,
        signals: &[(&HostVulkanTimelineSemaphore, u64)],
    ) -> Result<()> {
        let pending = {
            let mut guard = self.pending.lock();
            PendingState {
                bindings: std::mem::take(&mut guard.bindings),
                push_constants: std::mem::take(&mut guard.push_constants),
            }
        };

        for spec in &self.bindings {
            if !pending.bindings.contains_key(&spec.binding) {
                return Err(Error::GpuError(format!(
                    "Ray-tracing kernel '{}': binding {} ({:?}) not set before trace_rays",
                    self.label, spec.binding, spec.kind
                )));
            }
        }
        if self.push_constant_size > 0 && pending.push_constants.is_empty() {
            return Err(Error::GpuError(format!(
                "Ray-tracing kernel '{}': push constants not set before trace_rays",
                self.label
            )));
        }

        self.flush_descriptor_writes(&pending)?;

        unsafe {
            self.device
                .reset_command_buffer(self.command_buffer, vk::CommandBufferResetFlags::empty())
                .map_err(|e| {
                    Error::GpuError(format!(
                        "Ray-tracing kernel '{}': reset_command_buffer failed: {e}",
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
                        "Ray-tracing kernel '{}': begin_command_buffer failed: {e}",
                        self.label
                    ))
                })?;

            self.device.cmd_bind_pipeline(
                self.command_buffer,
                vk::PipelineBindPoint::RAY_TRACING_KHR,
                self.pipeline,
            );
            self.device.cmd_bind_descriptor_sets(
                self.command_buffer,
                vk::PipelineBindPoint::RAY_TRACING_KHR,
                self.pipeline_layout,
                0,
                &[self.descriptor_set],
                &[],
            );
            if self.push_constant_size > 0 {
                self.device.cmd_push_constants(
                    self.command_buffer,
                    self.pipeline_layout,
                    self.push_constant_stages,
                    0,
                    &pending.push_constants,
                );
            }

            self.device.cmd_trace_rays_khr(
                self.command_buffer,
                &self.sbt.raygen_region,
                &self.sbt.miss_region,
                &self.sbt.hit_region,
                &self.sbt.callable_region,
                width,
                height,
                depth,
            );
            let bound_buffers: Vec<vk::BufferMemoryBarrier2> = pending
                .bindings
                .values()
                .filter_map(|bound| match bound {
                    BindingResource::Buffer { buffer, .. } => Some(*buffer),
                    _ => None,
                })
                .map(|buffer| {
                    vk::BufferMemoryBarrier2::builder()
                        .src_stage_mask(vk::PipelineStageFlags2::RAY_TRACING_SHADER_KHR)
                        .src_access_mask(vk::AccessFlags2::SHADER_STORAGE_WRITE)
                        .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                        .dst_access_mask(
                            vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE,
                        )
                        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                        .buffer(buffer)
                        .offset(0)
                        .size(vk::WHOLE_SIZE)
                        .build()
                })
                .collect();
            if !bound_buffers.is_empty() {
                // Nothing keeps what a buffer was last left in for its next
                // reader to wait on.
                let dependency =
                    vk::DependencyInfo::builder().buffer_memory_barriers(&bound_buffers);
                self.device
                    .cmd_pipeline_barrier2(self.command_buffer, &dependency);
            }

            self.device
                .end_command_buffer(self.command_buffer)
                .map_err(|e| {
                    Error::GpuError(format!(
                        "Ray-tracing kernel '{}': end_command_buffer failed: {e}",
                        self.label
                    ))
                })?;

            let cmd_info = vk::CommandBufferSubmitInfo::builder()
                .command_buffer(self.command_buffer)
                .build();
            let cmd_infos = [cmd_info];
            let (wait_infos, signal_infos) =
                crate::vulkan::rhi::timeline_wait_and_signal_submit_infos(wait, signals);
            let submit = vk::SubmitInfo2::builder()
                .wait_semaphore_infos(&wait_infos)
                .command_buffer_infos(&cmd_infos)
                .signal_semaphore_infos(&signal_infos)
                .build();

            // Reset only once the trace is recorded, right before the submit
            // that signals it again: a trace refused before it leaves the
            // fence signaled, so the next wait for it does not hang.
            self.device.reset_fences(&[self.fence]).map_err(|e| {
                Error::GpuError(format!(
                    "Ray-tracing kernel '{}': reset_fences failed: {e}",
                    self.label
                ))
            })?;
            self.the_fence_awaits_an_accepted_submission
                .store(false, Ordering::Release);
            #[cfg(test)]
            if self.refuse_the_next_submit.swap(false, Ordering::AcqRel) {
                return Err(Error::GpuError(format!(
                    "Ray-tracing kernel '{}': a test refused the submit",
                    self.label
                )));
            }
            let this_submission = HostVulkanDevice::submit_to_queue_as(
                &self.vulkan_device,
                &self.label,
                self.queue,
                &[submit],
                self.fence,
            )?;
            self.the_fence_awaits_an_accepted_submission
                .store(true, Ordering::Release);
            self.submissions_using_it
                .note_a_submission_using_it(&this_submission);
            // The structures bound go with `pending` once this returns, while
            // the trace may still read them.
            for binding in pending.bindings.values() {
                if let BindingResource::AccelerationStructure {
                    structure_kept_alive,
                    ..
                } = binding
                {
                    structure_kept_alive
                        .host_inner()
                        .note_a_submission_reading_it(&this_submission);
                }
            }
        }

        Ok(())
    }

    /// Have the next trace's submit refused once its fence is reset, as a
    /// lost device refuses it.
    #[cfg(test)]
    pub(crate) fn refuse_the_next_submit(&self) {
        self.refuse_the_next_submit.store(true, Ordering::Release);
    }

    /// Wait on the kernel fence until the trace submitted last has completed;
    /// none to wait for when the queue accepted no trace since the fence was
    /// last reset.
    pub(crate) fn wait_for_the_trace_submitted(&self) -> Result<()> {
        if !self
            .the_fence_awaits_an_accepted_submission
            .load(Ordering::Acquire)
        {
            return Ok(());
        }
        unsafe {
            self.device
                .wait_for_every_fence_timed(&[self.fence], u64::MAX)
                .map(|_| ())
                .map_err(|e| {
                    Error::GpuError(format!(
                        "Ray-tracing kernel '{}': wait_for_fences (post-submit) failed: {e}",
                        self.label
                    ))
                })
        }
    }
}
