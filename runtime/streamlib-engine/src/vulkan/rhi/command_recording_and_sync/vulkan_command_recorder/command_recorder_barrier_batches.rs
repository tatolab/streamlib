// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Recording a batch of image and buffer barriers in one
//! `vkCmdPipelineBarrier2`.

use super::*;
use crate::vulkan::rhi::{BarrierBatch, ImageAspect, ImageBarrierOfABatch, StagesAndAccesses};

/// One barrier over every level of every layer of `texture`: what a barrier
/// that tracks no subresource of its own names. `None` for a texture with no
/// image.
pub(crate) fn one_barrier_over_the_whole_of(
    texture: &Texture,
    src: StagesAndAccesses,
    dst: StagesAndAccesses,
    layouts: (VulkanLayout, VulkanLayout),
) -> Option<ImageBarrierOfABatch> {
    use crate::host_rhi::HostTextureExt;
    let host_texture = texture.vulkan_inner();
    Some(ImageBarrierOfABatch {
        image: host_texture.image()?.as_raw(),
        aspect: ImageAspect::of_the_format(texture.format()),
        levels: 0..host_texture.mip_level_count(),
        layers: 0..host_texture.array_layer_count(),
        src,
        dst,
        old_layout: layouts.0,
        new_layout: layouts.1,
    })
}

impl RhiCommandRecorderInner {
    /// Record every barrier of `batch` in one `vkCmdPipelineBarrier2`, each
    /// over just the levels, layers and aspect it names, and nothing for an
    /// empty batch. The caller answers for each handle naming a live image
    /// or buffer the recording holds until its submission completes.
    #[tracing::instrument(level = "trace", skip(self, batch), fields(label = %self.label, images = batch.images.len(), buffers = batch.buffers.len()))]
    pub(crate) fn record_barrier_batch(&mut self, batch: &BarrierBatch) -> Result<()> {
        self.expect_recording("record_barrier_batch")?;
        if batch.is_empty() {
            return Ok(());
        }
        let on_a_compute_queue = self.submits_to_the_compute_queue();
        let named_on_this_queue = |side: StagesAndAccesses| {
            if on_a_compute_queue {
                side.as_a_compute_queue_names_it()
            } else {
                side
            }
        };
        let image_barriers: Vec<vk::ImageMemoryBarrier2> = batch
            .images
            .iter()
            .map(|barrier| {
                let (src, dst) = (
                    named_on_this_queue(barrier.src),
                    named_on_this_queue(barrier.dst),
                );
                vk::ImageMemoryBarrier2::builder()
                    .src_stage_mask(src.stages.as_vk())
                    .src_access_mask(src.accesses.as_vk())
                    .dst_stage_mask(dst.stages.as_vk())
                    .dst_access_mask(dst.accesses.as_vk())
                    .old_layout(barrier.old_layout.as_vk())
                    .new_layout(barrier.new_layout.as_vk())
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .image(vk::Image::from_raw(barrier.image))
                    .subresource_range(
                        vk::ImageSubresourceRange::builder()
                            .aspect_mask(match barrier.aspect {
                                ImageAspect::Color => vk::ImageAspectFlags::COLOR,
                                ImageAspect::Depth => vk::ImageAspectFlags::DEPTH,
                            })
                            .base_mip_level(barrier.levels.start)
                            .level_count(barrier.levels.len() as u32)
                            .base_array_layer(barrier.layers.start)
                            .layer_count(barrier.layers.len() as u32)
                            .build(),
                    )
                    .build()
            })
            .collect();
        let buffer_barriers: Vec<vk::BufferMemoryBarrier2> = batch
            .buffers
            .iter()
            .map(|barrier| {
                let (src, dst) = (
                    named_on_this_queue(barrier.src),
                    named_on_this_queue(barrier.dst),
                );
                vk::BufferMemoryBarrier2::builder()
                    .src_stage_mask(src.stages.as_vk())
                    .src_access_mask(src.accesses.as_vk())
                    .dst_stage_mask(dst.stages.as_vk())
                    .dst_access_mask(dst.accesses.as_vk())
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .buffer(vk::Buffer::from_raw(barrier.buffer))
                    .offset(0)
                    .size(vk::WHOLE_SIZE)
                    .build()
            })
            .collect();
        let dependency = vk::DependencyInfo::builder()
            .image_memory_barriers(&image_barriers)
            .buffer_memory_barriers(&buffer_barriers)
            .build();
        // SAFETY: the command buffer is recording, which `expect_recording`
        // checked, and the caller answers for every handle naming a live
        // image or buffer held until the submission completes.
        unsafe {
            self.device
                .cmd_pipeline_barrier2(self.command_buffer, &dependency);
        }
        Ok(())
    }
}
