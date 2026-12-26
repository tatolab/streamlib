// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Queue submission, and the one-shot queue family ownership transfers at the acquire and release boundary.

use super::*;

impl ConsumerVulkanDevice {
    /// Submit command buffers under the per-queue mutex.
    ///
    /// # Safety
    /// Standard `vkQueueSubmit2` preconditions apply (valid `submits`,
    /// valid optional `fence`, no concurrent native submits to `queue`
    /// outside this method).
    pub unsafe fn submit_to_queue(
        &self,
        queue: vk::Queue,
        submits: &[vk::SubmitInfo2],
        fence: vk::Fence,
    ) -> Result<()> {
        let _lock = self.queue_mutex.lock().unwrap_or_else(|e| e.into_inner());
        unsafe { self.device.queue_submit2(queue, submits, fence) }
            .map(|_| ())
            .map_err(|e| ConsumerRhiError::Gpu(format!("queue_submit2 failed: {e}")))
    }

    /// Producer-side QFOT release barrier — declares the surface's
    /// post-write `VkImageLayout` and transfers ownership to
    /// [`vk::QUEUE_FAMILY_EXTERNAL`] (core Vulkan 1.1) so a foreign
    /// device (host or peer subprocess) can subsequently acquire it.
    /// Pair with [`Self::acquire_from_foreign`] on the consumer side.
    ///
    /// One-shot synchronous submit on the device's queue: the
    /// transition is the producer's last GPU work for this surface
    /// before publishing, so blocking on the fence is the simple
    /// correct shape (and matches the cross-process IPC granularity).
    pub fn release_to_foreign(
        &self,
        image: vk::Image,
        src_layout: vk::ImageLayout,
        dst_layout: vk::ImageLayout,
    ) -> Result<()> {
        let barrier = self.release_to_foreign_barrier(image, src_layout, dst_layout);
        self.submit_one_shot_image_barriers(&[barrier])
    }

    /// [`Self::release_to_foreign`]'s barrier, recorded into `command_buffer`
    /// instead of a one-shot submission of its own: the release then runs
    /// after everything recorded ahead of it, and the caller learns it ran
    /// when that submission completes.
    ///
    /// Refused unless `recorded_for_queue_family` is this device's queue
    /// family, the only family a release from it names.
    ///
    /// # Safety
    /// `command_buffer` is recording, on a pool of `recorded_for_queue_family`
    /// on this device, and `image` is this device's.
    pub unsafe fn record_release_to_foreign(
        &self,
        command_buffer: vk::CommandBuffer,
        recorded_for_queue_family: u32,
        image: vk::Image,
        src_layout: vk::ImageLayout,
        dst_layout: vk::ImageLayout,
    ) -> Result<()> {
        self.refuse_a_command_buffer_of_another_queue_family(
            "record_release_to_foreign",
            recorded_for_queue_family,
        )?;
        let barrier = self.release_to_foreign_barrier(image, src_layout, dst_layout);
        unsafe { self.record_image_barriers(command_buffer, &[barrier]) };
        Ok(())
    }

    /// Record `barriers` into `command_buffer`, recording on this device.
    unsafe fn record_image_barriers(
        &self,
        command_buffer: vk::CommandBuffer,
        barriers: &[vk::ImageMemoryBarrier2],
    ) {
        let dependency = vk::DependencyInfo::builder().image_memory_barriers(barriers);
        unsafe {
            self.device
                .cmd_pipeline_barrier2(command_buffer, &dependency)
        };
    }

    fn release_to_foreign_barrier(
        &self,
        image: vk::Image,
        src_layout: vk::ImageLayout,
        dst_layout: vk::ImageLayout,
    ) -> vk::ImageMemoryBarrier2 {
        // EXTERNAL and not FOREIGN_EXT: the other owner is a Vulkan device of the same driver.
        vk::ImageMemoryBarrier2::builder()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::NONE)
            .dst_access_mask(vk::AccessFlags2::empty())
            .old_layout(src_layout)
            .new_layout(dst_layout)
            .src_queue_family_index(self.queue_family_owning(image))
            .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
            .image(image)
            .subresource_range(default_color_subresource_range())
            .build()
    }

    /// Consumer-side ownership acquire from [`vk::QUEUE_FAMILY_EXTERNAL`] of
    /// an image its producer left in `target`, which keeps what the producer
    /// wrote. No-op when `target` is UNDEFINED: nothing was written.
    ///
    /// The barrier names `target` as the old layout too. Naming UNDEFINED
    /// there, as a same-family transition of a freshly imported image must,
    /// lets the driver discard the contents, and NVIDIA's Windows driver
    /// discards those of a render target, in the memory every process shares.
    ///
    /// One-shot synchronous submit; the fence wait is the simple correct
    /// shape because the next consumer GPU work assumes the new layout
    /// is visible.
    pub fn acquire_from_foreign(&self, image: vk::Image, target: vk::ImageLayout) -> Result<()> {
        if target == vk::ImageLayout::UNDEFINED {
            return Ok(());
        }
        let barrier =
            self.acquire_from_foreign_barrier(image, target, vk::PipelineStageFlags2::NONE);
        self.submit_one_shot_image_barriers(&[barrier])
    }

    /// [`Self::acquire_from_foreign`]'s barrier, recorded into
    /// `command_buffer` instead of a one-shot submission of its own, its
    /// layout transition ordered after `after_stages` of whatever the
    /// submission waits on first — the semaphore wait for the foreign
    /// owner's write, so the acquire never runs ahead of that write. Records
    /// nothing when `target` is UNDEFINED.
    ///
    /// Vulkan ignores the source stages of an acquire from another queue
    /// family, so only a submission whose wait is at `ALL_COMMANDS` orders the
    /// acquire after it: `after_stages` must be `ALL_COMMANDS`, and the
    /// submission's wait with it.
    ///
    /// Refused unless `recorded_for_queue_family` is this device's queue
    /// family, the only family an acquire onto it names, and unless
    /// `after_stages` is `ALL_COMMANDS`.
    ///
    /// # Safety
    /// `command_buffer` is recording, on a pool of `recorded_for_queue_family`
    /// on this device, and `image` is this device's.
    pub unsafe fn record_acquire_from_foreign(
        &self,
        command_buffer: vk::CommandBuffer,
        recorded_for_queue_family: u32,
        image: vk::Image,
        target: vk::ImageLayout,
        after_stages: vk::PipelineStageFlags2,
    ) -> Result<()> {
        self.refuse_a_command_buffer_of_another_queue_family(
            "record_acquire_from_foreign",
            recorded_for_queue_family,
        )?;
        if target == vk::ImageLayout::UNDEFINED {
            return Ok(());
        }
        the_stages_an_acquire_orders_after(after_stages)?;
        let barrier = self.acquire_from_foreign_barrier(image, target, after_stages);
        unsafe { self.record_image_barriers(command_buffer, &[barrier]) };
        Ok(())
    }

    /// The acquire barrier into `target`.
    fn acquire_from_foreign_barrier(
        &self,
        image: vk::Image,
        target: vk::ImageLayout,
        after_stages: vk::PipelineStageFlags2,
    ) -> vk::ImageMemoryBarrier2 {
        vk::ImageMemoryBarrier2::builder()
            .src_stage_mask(after_stages)
            .src_access_mask(vk::AccessFlags2::empty())
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
            .old_layout(target)
            .new_layout(target)
            .src_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
            .dst_queue_family_index(self.queue_family_owning(image))
            .image(image)
            .subresource_range(default_color_subresource_range())
            .build()
    }

    fn refuse_a_command_buffer_of_another_queue_family(
        &self,
        operation: &str,
        recorded_for_queue_family: u32,
    ) -> Result<()> {
        if recorded_for_queue_family == self.queue_family_index {
            return Ok(());
        }
        Err(ConsumerRhiError::Configuration(format!(
            "{operation}: the command buffer is recorded for queue family \
             {recorded_for_queue_family}, and this device transfers ownership on its queue \
             family {} only",
            self.queue_family_index
        )))
    }

    /// Internal: one-shot pipeline barrier on the device queue. Caller
    /// passes already-built `vk::ImageMemoryBarrier2` values (including
    /// any chained pNext structs they need to keep alive); this helper
    /// handles command-pool/buffer/fence creation, submit, wait, and
    /// teardown.
    fn submit_one_shot_image_barriers(&self, barriers: &[vk::ImageMemoryBarrier2]) -> Result<()> {
        let device = &self.device;

        let pool = unsafe {
            device.create_command_pool(
                &vk::CommandPoolCreateInfo::builder()
                    .queue_family_index(self.queue_family_index)
                    .flags(vk::CommandPoolCreateFlags::TRANSIENT),
                None,
            )
        }
        .map_err(|e| ConsumerRhiError::Gpu(format!("qfot cmd pool: {e}")))?;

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
            ConsumerRhiError::Gpu(format!("qfot cmd buf: {e}"))
        })?[0];

        let fence =
            unsafe { device.create_fence(&vk::FenceCreateInfo::default(), None) }.map_err(|e| {
                unsafe { device.destroy_command_pool(pool, None) };
                ConsumerRhiError::Gpu(format!("qfot fence: {e}"))
            })?;

        unsafe {
            device.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::builder()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
        }
        .map_err(|e| ConsumerRhiError::Gpu(format!("begin qfot cb: {e}")))?;

        let dep = vk::DependencyInfo::builder().image_memory_barriers(barriers);
        unsafe { device.cmd_pipeline_barrier2(cb, &dep) };

        unsafe { device.end_command_buffer(cb) }
            .map_err(|e| ConsumerRhiError::Gpu(format!("end qfot cb: {e}")))?;

        let cb_submit = vk::CommandBufferSubmitInfo::builder()
            .command_buffer(cb)
            .build();
        let cb_submits = [cb_submit];
        let submit = vk::SubmitInfo2::builder()
            .command_buffer_infos(&cb_submits)
            .build();
        unsafe { self.submit_to_queue(self.queue, &[submit], fence) }?;
        unsafe { device.wait_for_fences(&[fence], true, u64::MAX) }
            .map_err(|e| ConsumerRhiError::Gpu(format!("qfot wait: {e}")))?;

        unsafe { device.destroy_fence(fence, None) };
        unsafe { device.destroy_command_pool(pool, None) };

        Ok(())
    }
}

/// Refuse `after_stages` narrower than `ALL_COMMANDS` for an acquire recorded
/// into a submission: Vulkan ignores the source stages of an acquire from
/// another queue family, so only a wait at `ALL_COMMANDS` orders it.
pub(crate) fn the_stages_an_acquire_orders_after(
    after_stages: vk::PipelineStageFlags2,
) -> Result<()> {
    if after_stages == vk::PipelineStageFlags2::ALL_COMMANDS {
        return Ok(());
    }
    Err(ConsumerRhiError::Configuration(format!(
        "record_acquire_from_foreign: an acquire from the foreign queue family is ordered after \
         a submission's wait only at ALL_COMMANDS, as Vulkan ignores its source stages; \
         {after_stages:?} does not order it"
    )))
}
