// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Filling a texture's mip chain on the GPU from its first level.

use super::*;
use crate::vulkan::rhi::{BarrierBatch, ImageAspect, ImageBarrierOfABatch, StagesAndAccesses};

impl RhiCommandRecorderInner {
    /// Refuse a mip fill of `texture` that cannot be recorded legally, naming
    /// why: no image, a depth format, a usage without both transfer
    /// directions, a format whose optimal tiling cannot be blitted with
    /// linear filtering, level 0 holding nothing, or a resting layout no
    /// barrier may end in.
    fn refuse_a_mip_fill_it_cannot_record(
        &self,
        texture: &Texture,
        layout_now: VulkanLayout,
        layout_at_rest: VulkanLayout,
    ) -> Result<vk::Image> {
        use crate::host_rhi::HostTextureExt;
        let refusal = |reason: String| {
            Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_mip_chain_from_its_first_level: {reason}",
                self.label
            ))
        };
        let image = texture
            .vulkan_inner()
            .image()
            .ok_or_else(|| refusal("the texture has no VkImage".into()))?;
        if layout_at_rest == VulkanLayout::UNDEFINED
            || layout_at_rest.as_vk() == vk::ImageLayout::PREINITIALIZED
        {
            return Err(refusal(format!(
                "{layout_at_rest:?} is not a layout a barrier may leave an image in; name the \
                 layout the levels rest in once filled"
            )));
        }
        if texture.format().is_depth() {
            return Err(refusal(format!(
                "{} is a depth format; the fill blits the color aspect with linear \
                 filtering, which a depth image does not take",
                texture.format().wire_name()
            )));
        }
        if texture.mip_level_count() <= 1 {
            return Ok(image);
        }
        if layout_now == VulkanLayout::UNDEFINED {
            return Err(refusal(
                "the texture's known layout is UNDEFINED, so level 0 holds no picture to fill \
                 the chain from"
                    .into(),
            ));
        }
        if !texture.supports_transfer_read() || !texture.supports_transfer_write() {
            return Err(refusal(
                "the texture was allocated without both \"copy_src\" and \"copy_dst\" usage; \
                 each level is blitted from the one before, which reads and writes the image"
                    .into(),
            ));
        }
        let vk_format = streamlib_consumer_rhi::texture_format_to_vk(texture.format());
        // SAFETY: a read of the physical device's format support, which the
        // instance owns for its lifetime.
        let optimal_tiling_features = unsafe {
            self.vulkan_device
                .instance()
                .get_physical_device_format_properties(
                    self.vulkan_device.physical_device(),
                    vk_format,
                )
        }
        .optimal_tiling_features;
        let features_a_linear_blit_needs = vk::FormatFeatureFlags::BLIT_SRC
            | vk::FormatFeatureFlags::BLIT_DST
            | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR;
        if !optimal_tiling_features.contains(features_a_linear_blit_needs) {
            return Err(refusal(format!(
                "{} cannot be blitted with linear filtering on this device (its optimal tiling \
                 lacks {:?}), so its chain cannot be filled on the GPU",
                texture.format().wire_name(),
                features_a_linear_blit_needs - optimal_tiling_features
            )));
        }
        Ok(image)
    }

    /// Fill every mip level of `texture` below level 0 from level 0: each
    /// level is a linear-filtered blit of the one before, so every texel of
    /// level i averages a 2x2 block of level i-1. A cube's six faces are each
    /// filled from their own level 0, in the same blits.
    ///
    /// `layout_now` is the layout every level of the image is in when the
    /// fill is recorded, with level 0 holding the picture. Every level leaves
    /// in `layout_at_rest`. Between the steps the levels sit in different
    /// transfer layouts, but the operation hands them all back in the one
    /// layout before it ends, so the texture keeps a single layout across its
    /// levels for whoever tracks it. Each level's prior contents are
    /// discarded.
    ///
    /// A one-level texture has nothing to fill, so only the move from
    /// `layout_now` to `layout_at_rest` is recorded, and nothing when the two
    /// are one layout.
    #[tracing::instrument(level = "trace", skip(self, texture), fields(label = %self.label, now = ?layout_now, at_rest = ?layout_at_rest))]
    pub(crate) fn record_mip_chain_from_its_first_level(
        &mut self,
        texture: &Texture,
        layout_now: VulkanLayout,
        layout_at_rest: VulkanLayout,
    ) -> Result<()> {
        self.expect_recording("record_mip_chain_from_its_first_level")?;
        let image = self.refuse_a_mip_fill_it_cannot_record(texture, layout_now, layout_at_rest)?;

        use crate::host_rhi::HostTextureExt;
        let host_texture = texture.vulkan_inner();
        let level_count = host_texture.mip_level_count();
        if level_count <= 1 {
            if layout_now == layout_at_rest {
                return Ok(());
            }
            return self.record_image_barrier(
                texture,
                layout_now,
                layout_at_rest,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::ALL_COMMANDS,
                VulkanAccess::MEMORY_WRITE,
                VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE,
            );
        }

        let layer_count = host_texture.array_layer_count();
        let raw_image = image.as_raw();
        let levels_of_the_chain =
            |levels: std::ops::Range<u32>,
             src: StagesAndAccesses,
             dst: StagesAndAccesses,
             layouts: (VulkanLayout, VulkanLayout)| {
                ImageBarrierOfABatch {
                    image: raw_image,
                    aspect: ImageAspect::Color,
                    levels,
                    layers: 0..layer_count,
                    src,
                    dst,
                    old_layout: layouts.0,
                    new_layout: layouts.1,
                }
            };
        let transfer_read =
            StagesAndAccesses::of(VulkanStage::ALL_TRANSFER, VulkanAccess::TRANSFER_READ);
        let transfer_write =
            StagesAndAccesses::of(VulkanStage::ALL_TRANSFER, VulkanAccess::TRANSFER_WRITE);
        // Whatever touched the image before this recording, on any stage, is
        // waited on: an earlier submission may still be writing level 0 or
        // reading any level.
        let everything_earlier =
            StagesAndAccesses::of(VulkanStage::ALL_COMMANDS, VulkanAccess::MEMORY_WRITE);
        // Level 0 keeps its picture and becomes the first blit's source; the
        // levels below are about to be overwritten, so they enter from
        // UNDEFINED.
        self.record_barrier_batch(&BarrierBatch {
            images: vec![
                levels_of_the_chain(
                    0..1,
                    everything_earlier,
                    transfer_read,
                    (layout_now, VulkanLayout::TRANSFER_SRC_OPTIMAL),
                ),
                levels_of_the_chain(
                    1..level_count,
                    everything_earlier,
                    transfer_write,
                    (VulkanLayout::UNDEFINED, VulkanLayout::TRANSFER_DST_OPTIMAL),
                ),
            ],
            buffers: Vec::new(),
        })?;
        self.record_mip_chain_blits_between_its_levels(texture, image);
        // Every level but the last is the source of the blit below it now,
        // and the last the destination of its own, so two barriers hand the
        // whole chain back in one layout.
        let into_the_layout_at_rest = StagesAndAccesses::of(
            VulkanStage::ALL_COMMANDS,
            VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE,
        );
        let read_and_written = transfer_read.and(transfer_write);
        self.record_barrier_batch(&BarrierBatch {
            images: vec![
                levels_of_the_chain(
                    0..level_count - 1,
                    read_and_written,
                    into_the_layout_at_rest,
                    (VulkanLayout::TRANSFER_SRC_OPTIMAL, layout_at_rest),
                ),
                levels_of_the_chain(
                    level_count - 1..level_count,
                    transfer_write,
                    into_the_layout_at_rest,
                    (VulkanLayout::TRANSFER_DST_OPTIMAL, layout_at_rest),
                ),
            ],
            buffers: Vec::new(),
        })
    }

    /// Blit each level of `texture`'s `image` below level 0 from the one
    /// above it, with linear filtering, every layer at once. Level 0 is in
    /// `TRANSFER_SRC_OPTIMAL` and every level below it in
    /// `TRANSFER_DST_OPTIMAL` when this is recorded, each behind the
    /// caller's barrier; each level but the last is moved to
    /// `TRANSFER_SRC_OPTIMAL` once written, behind a transfer-to-transfer
    /// barrier, to be the next blit's source, and the last stays in
    /// `TRANSFER_DST_OPTIMAL`.
    fn record_mip_chain_blits_between_its_levels(&self, texture: &Texture, image: vk::Image) {
        use crate::host_rhi::HostTextureExt;
        let host_texture = texture.vulkan_inner();
        let level_count = host_texture.mip_level_count();
        let device = &self.device;
        let command_buffer = self.command_buffer;
        for level in 1..level_count {
            let (source_width, source_height) = host_texture.mip_level_extent(level - 1);
            let (width, height) = host_texture.mip_level_extent(level);
            let color_layer_of = |mip_level: u32| {
                vk::ImageSubresourceLayers::builder()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .mip_level(mip_level)
                    .base_array_layer(0)
                    .layer_count(host_texture.array_layer_count())
                    .build()
            };
            let blit = vk::ImageBlit {
                src_subresource: color_layer_of(level - 1),
                src_offsets: [
                    vk::Offset3D { x: 0, y: 0, z: 0 },
                    vk::Offset3D {
                        x: source_width as i32,
                        y: source_height as i32,
                        z: 1,
                    },
                ],
                dst_subresource: color_layer_of(level),
                dst_offsets: [
                    vk::Offset3D { x: 0, y: 0, z: 0 },
                    vk::Offset3D {
                        x: width as i32,
                        y: height as i32,
                        z: 1,
                    },
                ],
            };
            // SAFETY: level - 1 is in TRANSFER_SRC_OPTIMAL and level in
            // TRANSFER_DST_OPTIMAL, each behind the barrier recorded before.
            unsafe {
                device.cmd_blit_image(
                    command_buffer,
                    image,
                    vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                    image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &[blit],
                    vk::Filter::LINEAR,
                );
            }
            if level + 1 == level_count {
                continue;
            }
            // The level just written is the next blit's source.
            let written_to_read = [vk::ImageMemoryBarrier2::builder()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::TRANSFER_SRC_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image)
                .subresource_range(
                    vk::ImageSubresourceRange::builder()
                        .aspect_mask(vk::ImageAspectFlags::COLOR)
                        .base_mip_level(level)
                        .level_count(1)
                        .base_array_layer(0)
                        .layer_count(vk::REMAINING_ARRAY_LAYERS)
                        .build(),
                )
                .build()];
            let dependency = vk::DependencyInfo::builder()
                .image_memory_barriers(&written_to_read)
                .build();
            // SAFETY: the command buffer is recording and the barrier names
            // this texture's live image.
            unsafe { device.cmd_pipeline_barrier2(command_buffer, &dependency) };
        }
    }
}
