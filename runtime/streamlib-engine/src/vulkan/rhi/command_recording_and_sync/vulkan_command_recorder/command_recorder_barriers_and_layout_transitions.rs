// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Image and buffer barriers, image layout transitions, and the release of an image to the external queue family.

use super::command_recorder_barrier_batches::one_barrier_over_the_whole_of;
use super::*;
use crate::vulkan::rhi::{BarrierBatch, BufferBarrierOfABatch, StagesAndAccesses};

/// Every mip level of every array layer of an image, of `aspect_mask`.
pub(super) fn every_subresource_of_aspect(
    aspect_mask: vk::ImageAspectFlags,
) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::builder()
        .aspect_mask(aspect_mask)
        .base_mip_level(0)
        .level_count(vk::REMAINING_MIP_LEVELS)
        .base_array_layer(0)
        .layer_count(vk::REMAINING_ARRAY_LAYERS)
        .build()
}

impl RhiCommandRecorderInner {
    /// Image layout transition over every level of every layer, of the
    /// color aspect. Caller supplies `from_layout` (typically
    /// `registration.current_layout()` from `TextureRegistration`), the
    /// target `to_layout`, and the surrounding stage/access masks.
    /// Records it as a batch of one; updating any `TextureRegistration` after the barrier is
    /// the caller's responsibility.
    #[tracing::instrument(level = "trace", skip(self, texture), fields(label = %self.label, from = ?from_layout, to = ?to_layout))]
    pub(crate) fn record_image_barrier(
        &mut self,
        texture: &Texture,
        from_layout: VulkanLayout,
        to_layout: VulkanLayout,
        from_stage: VulkanStage,
        to_stage: VulkanStage,
        from_access: VulkanAccess,
        to_access: VulkanAccess,
    ) -> Result<()> {
        self.expect_recording("record_image_barrier")?;
        let barrier = one_barrier_over_the_whole_of(
            texture,
            StagesAndAccesses::of(from_stage, from_access),
            StagesAndAccesses::of(to_stage, to_access),
            (from_layout, to_layout),
        )
        .ok_or_else(|| {
            Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_image_barrier: texture has no VkImage",
                self.label
            ))
        })?;
        self.record_barrier_batch(&BarrierBatch {
            images: vec![barrier],
            buffers: Vec::new(),
        })
    }

    /// Release `texture` to `VK_QUEUE_FAMILY_EXTERNAL` in `layout`, after
    /// every earlier write, so an importer in another process or API
    /// acquires what was written.
    pub(crate) fn record_image_release_to_the_external_queue_family(
        &mut self,
        texture: &Texture,
        layout: VulkanLayout,
    ) -> Result<()> {
        self.expect_recording("record_image_release_to_the_external_queue_family")?;

        use crate::host_rhi::HostTextureExt;
        let image = texture.vulkan_inner().image().ok_or_else(|| {
            Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_image_release_to_the_external_queue_family: \
                 texture has no VkImage",
                self.label
            ))
        })?;
        let barrier = vk::ImageMemoryBarrier2::builder()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::NONE)
            .dst_access_mask(vk::AccessFlags2::empty())
            .old_layout(layout.as_vk())
            .new_layout(layout.as_vk())
            .src_queue_family_index(self.vulkan_device.queue_family_owning(image))
            .dst_queue_family_index(vk::QUEUE_FAMILY_EXTERNAL)
            .image(image)
            .subresource_range(every_subresource_of_aspect(vk::ImageAspectFlags::COLOR))
            .build();
        let barriers = [barrier];
        let dep = vk::DependencyInfo::builder()
            .image_memory_barriers(&barriers)
            .build();
        unsafe {
            self.device.cmd_pipeline_barrier2(self.command_buffer, &dep);
        }
        Ok(())
    }

    /// Buffer memory barrier covering the whole buffer.
    #[tracing::instrument(level = "trace", skip(self, buffer), fields(label = %self.label))]
    pub(crate) fn record_buffer_barrier(
        &mut self,
        buffer: &(impl VulkanBufferLike + ?Sized),
        from_stage: VulkanStage,
        to_stage: VulkanStage,
        from_access: VulkanAccess,
        to_access: VulkanAccess,
    ) -> Result<()> {
        self.record_barrier_batch(&BarrierBatch {
            images: Vec::new(),
            buffers: vec![BufferBarrierOfABatch {
                buffer: buffer.vk_buffer().as_raw(),
                src: StagesAndAccesses::of(from_stage, from_access),
                dst: StagesAndAccesses::of(to_stage, to_access),
            }],
        })
    }
}
