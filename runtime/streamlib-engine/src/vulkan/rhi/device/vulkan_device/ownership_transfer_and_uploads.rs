// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;

use crate::core::Result;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::vulkan::rhi::VulkanTextureLike;
use crate::vulkan::rhi::device::host_waits_on_gpu_work::HostWaitsOnGpuWorkTimed;
use crate::vulkan::rhi::{HostVulkanTexture, HostVulkanTimelineSemaphore};

#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::PixelBufferUploadFinalTextureLayout;
use super::{HostVulkanDevice, host_default_color_subresource_range};

impl HostVulkanDevice {
    /// Copy a host-visible VkBuffer to a device-local VkImage (RGBA upload).
    ///
    /// Transitions the image UNDEFINED → TRANSFER_DST → the destination's
    /// usage-legal terminal layout, which it returns for the caller to
    /// publish.
    ///
    /// The buffer is written into mip level 0. The transitions cover every
    /// level, so on a texture with a chain the other levels lose their
    /// contents and end in the same terminal layout as level 0, ready for
    /// [`crate::vulkan::rhi::RhiCommandRecorder::record_mip_chain_from_its_first_level`]
    /// to fill them from it.
    ///
    /// Creates and destroys a transient command pool + command buffer + fence
    /// per call — fine for one-shot uses (texture init from a fixture), wrong
    /// for the per-frame hot path. Hot-path callers should use
    /// [`HostVulkanUploadResources`] + [`Self::upload_buffer_to_image_amortized`]
    /// instead.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub unsafe fn upload_buffer_to_image(
        &self,
        src_buffer: vk::Buffer,
        dst_texture: &HostVulkanTexture,
        width: u32,
        height: u32,
    ) -> crate::core::Result<PixelBufferUploadFinalTextureLayout> {
        let (final_texture_layout, upload_in_flight) = unsafe {
            self.submit_an_upload_of_buffer_to_image(
                src_buffer,
                dst_texture,
                width,
                height,
                None,
                &[],
            )
        }?;
        upload_in_flight.wait_for_completion()?;
        Ok(final_texture_layout)
    }

    /// Submit [`Self::upload_buffer_to_image`]'s copy and transitions without
    /// waiting for them, GPU-waiting `wait` (`(timeline, value)`) before they
    /// run where there is one, and signaling each `(timeline, value)` of
    /// `signals` once they have completed. Answers the layout the upload
    /// leaves the texture in beside the submission in flight. Each signal
    /// value MUST be strictly greater than its timeline's current counter and
    /// every value already submitted to it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) unsafe fn submit_an_upload_of_buffer_to_image(
        &self,
        src_buffer: vk::Buffer,
        dst_texture: &HostVulkanTexture,
        width: u32,
        height: u32,
        wait: Option<(&HostVulkanTimelineSemaphore, u64)>,
        signals: &[(&HostVulkanTimelineSemaphore, u64)],
    ) -> crate::core::Result<(
        PixelBufferUploadFinalTextureLayout,
        OneShotSubmissionInFlight<'_>,
    )> {
        let (mut upload_in_flight, cb) = self.a_one_shot_submission_to_record("upload")?;
        let final_texture_layout = unsafe {
            self.record_and_submit_buffer_to_image(
                cb,
                upload_in_flight.fence,
                src_buffer,
                dst_texture,
                vk::Extent2D { width, height },
                wait,
                signals,
            )
        }?;
        upload_in_flight.submitted = true;
        Ok((final_texture_layout, upload_in_flight))
    }

    /// Amortized hot-path variant of [`Self::upload_buffer_to_image`].
    ///
    /// Reuses caller-provided pool / command buffer / fence — no
    /// `vkCreateCommandPool` / `vkAllocateCommandBuffers` / `vkCreateFence`
    /// per call. The cb is reset (its pool must have
    /// `RESET_COMMAND_BUFFER_BIT`) and the fence is reset before recording.
    /// Submits to the shared queue and blocks on the fence (same sync
    /// model as the per-call variant; only the resource churn is removed).
    ///
    /// Used by [`crate::core::context::TextureRing`]'s per-slot upload
    /// path.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub unsafe fn upload_buffer_to_image_amortized(
        &self,
        cb: vk::CommandBuffer,
        fence: vk::Fence,
        src_buffer: vk::Buffer,
        dst_texture: &HostVulkanTexture,
        width: u32,
        height: u32,
    ) -> crate::core::Result<PixelBufferUploadFinalTextureLayout> {
        use crate::core::Error;

        let device = self.device();
        // Fence may be signaled (from prior submit on this slot) or
        // unsignaled (first use). Reset unconditionally.
        unsafe { device.reset_fences(&[fence]) }
            .map_err(|e| Error::GpuError(format!("amortized upload reset fence: {e}")))?;
        // Cb may be in executable (recorded but not submitted), pending
        // (submitted, before fence wait), or initial state. We just
        // fenced-waited (or first use), so it's safe to reset.
        unsafe { device.reset_command_buffer(cb, vk::CommandBufferResetFlags::empty()) }
            .map_err(|e| Error::GpuError(format!("amortized upload reset cb: {e}")))?;

        let final_texture_layout = unsafe {
            self.record_and_submit_buffer_to_image(
                cb,
                fence,
                src_buffer,
                dst_texture,
                vk::Extent2D { width, height },
                None,
                &[],
            )
        }?;
        unsafe { device.wait_for_every_fence_timed(&[fence], u64::MAX) }
            .map_err(|e| Error::GpuError(format!("wait: {e}")))?;
        Ok(final_texture_layout)
    }

    /// Shared by [`Self::submit_an_upload_of_buffer_to_image`] and
    /// [`Self::upload_buffer_to_image_amortized`]: records the
    /// UNDEFINED → TRANSFER_DST → copy → usage-legal terminal layout
    /// sequence into `cb` and submits it to the shared queue
    /// (mutex-protected), GPU-waiting `wait` and signaling `signals` and
    /// `fence`, without waiting for it. Caller owns cb + fence lifecycle.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    unsafe fn record_and_submit_buffer_to_image(
        &self,
        cb: vk::CommandBuffer,
        fence: vk::Fence,
        src_buffer: vk::Buffer,
        dst_texture: &HostVulkanTexture,
        copied_extent: vk::Extent2D,
        wait: Option<(&HostVulkanTimelineSemaphore, u64)>,
        signals: &[(&HostVulkanTimelineSemaphore, u64)],
    ) -> crate::core::Result<PixelBufferUploadFinalTextureLayout> {
        use crate::core::Error;

        let device = self.device();
        let queue = self.queue;

        let dst_image = dst_texture.image().ok_or_else(|| {
            Error::GpuError("buffer-to-image upload destination has no VkImage".into())
        })?;
        // Chosen here, at the barrier that records it, rather than by
        // the caller that publishes it.
        let final_texture_layout = dst_texture.terminal_layout_for_shader_read_access();

        unsafe {
            device.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::builder()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
        }
        .map_err(|e| Error::GpuError(format!("begin cb: {e}")))?;

        // Barrier: UNDEFINED → TRANSFER_DST
        let barrier_to_dst = vk::ImageMemoryBarrier2::builder()
            .src_stage_mask(vk::PipelineStageFlags2::NONE)
            .src_access_mask(vk::AccessFlags2::empty())
            .dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(dst_image)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: vk::REMAINING_MIP_LEVELS,
                base_array_layer: 0,
                layer_count: vk::REMAINING_ARRAY_LAYERS,
            });
        let barriers_to_dst = [barrier_to_dst];
        let dep_to_dst = vk::DependencyInfo::builder().image_memory_barriers(&barriers_to_dst);
        unsafe { device.cmd_pipeline_barrier2(cb, &dep_to_dst) };

        // Copy buffer → image
        let region = vk::BufferImageCopy {
            buffer_offset: 0,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image_subresource: vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            },
            image_offset: vk::Offset3D::default(),
            image_extent: vk::Extent3D {
                width: copied_extent.width,
                height: copied_extent.height,
                depth: 1,
            },
        };
        unsafe {
            device.cmd_copy_buffer_to_image(
                cb,
                src_buffer,
                dst_image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[region],
            )
        };

        // Barrier: TRANSFER_DST → the destination's usage-legal terminal
        // layout. The destination scope covers every command stage
        // because a GENERAL-terminal image's next consumer is a storage
        // descriptor, a color attachment or a transfer read, none of
        // which a sampled-read scope would cover.
        let barrier_to_read = vk::ImageMemoryBarrier2::builder()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(final_texture_layout.as_vk())
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(dst_image)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: vk::REMAINING_MIP_LEVELS,
                base_array_layer: 0,
                layer_count: vk::REMAINING_ARRAY_LAYERS,
            });
        let barriers_to_read = [barrier_to_read];
        let dep_to_read = vk::DependencyInfo::builder().image_memory_barriers(&barriers_to_read);
        unsafe { device.cmd_pipeline_barrier2(cb, &dep_to_read) };

        unsafe { device.end_command_buffer(cb) }
            .map_err(|e| Error::GpuError(format!("end cb: {e}")))?;

        let (wait_infos, signal_infos) =
            crate::vulkan::rhi::timeline_wait_and_signal_submit_infos(wait, signals);
        let cb_submit = vk::CommandBufferSubmitInfo::builder()
            .command_buffer(cb)
            .build();
        let cb_submits = [cb_submit];
        let submit = vk::SubmitInfo2::builder()
            .wait_semaphore_infos(&wait_infos)
            .command_buffer_infos(&cb_submits)
            .signal_semaphore_infos(&signal_infos)
            .build();
        unsafe { self.submit_to_queue(queue, &[submit], fence) }?;

        Ok(PixelBufferUploadFinalTextureLayout {
            final_texture_layout,
        })
    }

    /// Whether this device supports content-preserving QFOT for
    /// cross-process layout coordination per #633: the optional
    /// `VK_EXT_external_memory_acquire_unmodified` extension was
    /// enabled at construction.
    ///
    /// `VK_QUEUE_FAMILY_EXTERNAL` (the queue family index used for
    /// QFOT src/dst) is core Vulkan 1.1 and is always available; only
    /// the acquire-unmodified extension is the meaningful gate.
    /// Structurally permanent `false` on NVIDIA Linux per current
    /// driver roadmap (extension not on NVIDIA's published support
    /// list as of 2026-05-03); Mesa is the eventual landing point.
    pub fn supports_qfot_acquire_unmodified(&self) -> bool {
        self.has_acquire_unmodified
    }

    /// Producer-side QFOT release barrier — declares the surface's
    /// post-write `VkImageLayout` and transfers ownership to
    /// [`vk::QUEUE_FAMILY_EXTERNAL`] (core Vulkan 1.1) so a foreign
    /// device (host or peer subprocess) can subsequently acquire it.
    /// Pair with [`Self::acquire_from_foreign`] on the consumer side.
    ///
    /// One-shot synchronous submit on the host graphics queue.
    /// Caller is responsible for publishing the post-release layout
    /// to the surface-share daemon via
    /// `SurfaceStore::update_image_layout`.
    ///
    /// When [`Self::supports_qfot_acquire_unmodified`] is `false`,
    /// falls back to a same-family layout transition; content
    /// preservation across the consumer's import is then driver-
    /// empirical on DMA-BUF.
    pub fn release_to_foreign(
        &self,
        image: vk::Image,
        src_layout: vk::ImageLayout,
        dst_layout: vk::ImageLayout,
    ) -> Result<()> {
        // `VK_QUEUE_FAMILY_EXTERNAL` is core Vulkan 1.1 (promoted from
        // VK_KHR_external_memory) — always available. The Khronos
        // proposal for `VK_EXT_external_memory_acquire_unmodified`
        // permits either EXTERNAL or FOREIGN_EXT as the src/dst; for
        // cross-process Vulkan-to-Vulkan handoff EXTERNAL is the
        // idiomatic choice (FOREIGN_EXT is for non-Vulkan foreign
        // owners, and the OpenGL adapter doesn't issue Vulkan
        // barriers from GL writes anyway).
        let barrier = vk::ImageMemoryBarrier2::builder()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::NONE)
            .dst_access_mask(vk::AccessFlags2::empty())
            .old_layout(src_layout)
            .new_layout(dst_layout)
            .src_queue_family_index(self.queue_family_owning(image))
            .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
            .image(image)
            .subresource_range(host_default_color_subresource_range())
            .build();
        self.submit_one_shot_image_barriers(&[barrier], None, &[])?
            .wait_for_completion()
    }

    /// Consumer-side QFOT acquire barrier — receives ownership from
    /// [`vk::QUEUE_FAMILY_EXTERNAL`] (core Vulkan 1.1) and transitions
    /// the imported `VkImage`'s tracker into `target` so subsequent
    /// host-side consumer barriers (`oldLayout = target → next`) are
    /// validation-clean per VUID-VkImageMemoryBarrier-oldLayout-01197.
    ///
    /// When [`Self::supports_qfot_acquire_unmodified`] is `true`,
    /// chains `VkExternalMemoryAcquireUnmodifiedEXT { acquireUnmodifiedMemory =
    /// VK_TRUE }` so the producer's content survives the transfer per
    /// Vulkan spec. When `false`, falls back to bridging
    /// `UNDEFINED → target` — content discard permitted by spec, but
    /// in practice DMA-BUF kernel-side memory contents are preserved
    /// on every modern Linux Vulkan driver (NVIDIA confirmed; Mesa
    /// iris/radeonsi follow the same convention).
    ///
    /// No-op when `target == UNDEFINED` (nothing to transition into).
    /// Path 2 of
    /// [`crate::core::context::GpuContext::resolve_texture_registration_by_surface_id`]
    /// calls this to align the consumer-side VkImage tracker with the
    /// surface-share IPC's `current_image_layout` (#633).
    pub fn acquire_from_foreign(&self, image: vk::Image, target: vk::ImageLayout) -> Result<()> {
        match self.submit_an_acquire_from_foreign(image, target, None, &[])? {
            Some(acquire_in_flight) => acquire_in_flight.wait_for_completion(),
            None => Ok(()),
        }
    }

    /// Submit [`Self::acquire_from_foreign`]'s barrier without waiting for
    /// it, GPU-waiting `wait` (`(timeline, value)`) before it runs where there
    /// is one, and signaling each `(timeline, value)` of `signals` once it has
    /// completed; `None` when `target == UNDEFINED`, with nothing submitted.
    /// Each signal value MUST be strictly greater than its timeline's current
    /// counter and every value already submitted to it.
    pub(crate) fn submit_an_acquire_from_foreign(
        &self,
        image: vk::Image,
        target: vk::ImageLayout,
        wait: Option<(&HostVulkanTimelineSemaphore, u64)>,
        signals: &[(&HostVulkanTimelineSemaphore, u64)],
    ) -> Result<Option<OneShotSubmissionInFlight<'_>>> {
        if target == vk::ImageLayout::UNDEFINED {
            return Ok(None);
        }
        // QFOT path requires only `VK_EXT_external_memory_acquire_unmodified`;
        // `VK_QUEUE_FAMILY_EXTERNAL` is core Vulkan 1.1 and always
        // available. When the optional extension is absent (NVIDIA
        // Linux today and for the foreseeable future), fall back to
        // bridging UNDEFINED → target as a same-family transition.
        let use_qfot = self.has_acquire_unmodified;
        let own_family = self.queue_family_owning(image);
        let (src_qf, src_layout) = if use_qfot {
            (vk::QUEUE_FAMILY_EXTERNAL, target)
        } else {
            (own_family, vk::ImageLayout::UNDEFINED)
        };
        // The chained `VkExternalMemoryAcquireUnmodifiedEXT` lives on
        // the stack here — must outlive the call to
        // `submit_one_shot_image_barriers` because the built barrier
        // holds a raw pointer to it via pNext.
        let mut acquire_unmodified = vk::ExternalMemoryAcquireUnmodifiedEXT::builder()
            .acquire_unmodified_memory(true)
            .build();
        let mut barrier_builder = vk::ImageMemoryBarrier2::builder()
            .src_stage_mask(vk::PipelineStageFlags2::NONE)
            .src_access_mask(vk::AccessFlags2::empty())
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
            .old_layout(src_layout)
            .new_layout(target)
            .src_queue_family_index(src_qf)
            .dst_queue_family_index(own_family)
            .image(image)
            .subresource_range(host_default_color_subresource_range());
        if use_qfot {
            barrier_builder = barrier_builder.push_next(&mut acquire_unmodified);
        }
        let barrier = barrier_builder.build();
        self.submit_one_shot_image_barriers(&[barrier], wait, signals)
            .map(Some)
    }

    /// Internal: one-shot pipeline barrier on the host graphics queue,
    /// GPU-waiting `wait` before it runs and signaling each of `signals` once
    /// it has completed. Caller passes already-built `vk::ImageMemoryBarrier2`
    /// values (including any chained pNext structs they keep alive on their
    /// own stack); this helper creates the command pool, buffer and fence,
    /// records and submits the barriers, and answers the submission in flight,
    /// whose wait frees the pool and fence once it completes.
    fn submit_one_shot_image_barriers(
        &self,
        barriers: &[vk::ImageMemoryBarrier2],
        wait: Option<(&HostVulkanTimelineSemaphore, u64)>,
        signals: &[(&HostVulkanTimelineSemaphore, u64)],
    ) -> Result<OneShotSubmissionInFlight<'_>> {
        use crate::core::Error;

        let device = self.device();
        let queue = self.queue;
        let (mut in_flight, cb) = self.a_one_shot_submission_to_record("qfot")?;

        unsafe {
            device.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::builder()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
        }
        .map_err(|e| Error::GpuError(format!("begin qfot cb: {e}")))?;

        let dep = vk::DependencyInfo::builder().image_memory_barriers(barriers);
        unsafe { device.cmd_pipeline_barrier2(cb, &dep) };

        unsafe { device.end_command_buffer(cb) }
            .map_err(|e| Error::GpuError(format!("end qfot cb: {e}")))?;

        let (wait_infos, signal_infos) =
            crate::vulkan::rhi::timeline_wait_and_signal_submit_infos(wait, signals);
        let cb_submit = vk::CommandBufferSubmitInfo::builder()
            .command_buffer(cb)
            .build();
        let cb_submits = [cb_submit];
        let submit = vk::SubmitInfo2::builder()
            .wait_semaphore_infos(&wait_infos)
            .command_buffer_infos(&cb_submits)
            .signal_semaphore_infos(&signal_infos)
            .build();
        unsafe { self.submit_to_queue(queue, &[submit], in_flight.fence) }?;
        in_flight.submitted = true;
        Ok(in_flight)
    }

    /// A transient command pool on the host graphics queue's family, one
    /// command buffer from it and an unsignaled fence, for one submission;
    /// `purpose` names them in a refusal. Every refusal before the
    /// submission is marked submitted frees the pool and the fence with the
    /// answered guard.
    fn a_one_shot_submission_to_record(
        &self,
        purpose: &str,
    ) -> Result<(OneShotSubmissionInFlight<'_>, vk::CommandBuffer)> {
        use crate::core::Error;

        let device = self.device();
        let pool = unsafe {
            device.create_command_pool(
                &vk::CommandPoolCreateInfo::builder()
                    .queue_family_index(self.queue_family_index)
                    .flags(vk::CommandPoolCreateFlags::TRANSIENT),
                None,
            )
        }
        .map_err(|e| Error::GpuError(format!("{purpose} cmd pool: {e}")))?;

        let cb = unsafe {
            device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::builder()
                    .command_pool(pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
        }
        .map_err(|e| {
            unsafe { device.destroy_command_pool(pool, None) };
            Error::GpuError(format!("{purpose} cmd buf: {e}"))
        })?[0];

        let fence =
            unsafe { device.create_fence(&vk::FenceCreateInfo::default(), None) }.map_err(|e| {
                unsafe { device.destroy_command_pool(pool, None) };
                Error::GpuError(format!("{purpose} fence: {e}"))
            })?;
        Ok((
            OneShotSubmissionInFlight {
                device: self,
                pool,
                fence,
                submitted: false,
            },
            cb,
        ))
    }
}

/// A one-shot submission's command pool and fence, freed once the
/// submission has completed: by [`Self::wait_for_completion`], or, let go of
/// without it, after waiting for the submission on drop.
pub(crate) struct OneShotSubmissionInFlight<'device> {
    device: &'device HostVulkanDevice,
    pool: vk::CommandPool,
    fence: vk::Fence,
    submitted: bool,
}

impl OneShotSubmissionInFlight<'_> {
    /// Block until the submission has completed, then free its pool and fence.
    pub(crate) fn wait_for_completion(mut self) -> Result<()> {
        self.wait_once()?;
        self.submitted = false;
        Ok(())
    }

    fn wait_once(&self) -> Result<()> {
        if !self.submitted {
            return Ok(());
        }
        unsafe {
            self.device
                .device()
                .wait_for_every_fence_timed(&[self.fence], u64::MAX)
        }
        .map(|_| ())
        .map_err(|e| crate::core::Error::GpuError(format!("one-shot submission wait: {e}")))
    }
}

impl Drop for OneShotSubmissionInFlight<'_> {
    fn drop(&mut self) {
        // A submission whose wait was refused may still be running: its pool
        // and fence are leaked rather than freed under the GPU.
        if self.wait_once().is_err() {
            return;
        }
        let device = self.device.device();
        unsafe { device.destroy_fence(self.fence, None) };
        unsafe { device.destroy_command_pool(self.pool, None) };
    }
}
