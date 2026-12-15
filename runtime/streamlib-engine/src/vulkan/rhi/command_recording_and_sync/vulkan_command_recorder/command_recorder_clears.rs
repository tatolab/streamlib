// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Clearing every level and layer of a texture to one value on the GPU.

use super::command_recorder_barriers_and_layout_transitions::every_subresource_of_aspect;
use super::*;

/// The value a whole texture is cleared to, of its aspect.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum WholeTextureClearedTo {
    /// Red, green, blue and alpha, for a color texture.
    Color([f32; 4]),
    /// One depth, for a depth texture.
    Depth(f32),
}

impl RhiCommandRecorderInner {
    /// Clear every mip level of every layer of `texture` to `value`, the
    /// texture in `layout_now` when this is recorded, and leave it in
    /// `TRANSFER_DST_OPTIMAL`, which [`Self::record_clear_of_a_whole_texture`]
    /// returns. Whatever the image held is discarded, so it enters from any
    /// layout; whatever touched it before, on any stage, is waited on.
    /// Refused for a texture with no image, one allocated without
    /// `copy_dst` usage, and a value of the other aspect than its format.
    #[tracing::instrument(level = "trace", skip(self, texture), fields(label = %self.label, now = ?layout_now))]
    pub(crate) fn record_clear_of_a_whole_texture(
        &mut self,
        texture: &Texture,
        layout_now: VulkanLayout,
        value: WholeTextureClearedTo,
    ) -> Result<VulkanLayout> {
        self.expect_recording("record_clear_of_a_whole_texture")?;
        use crate::host_rhi::HostTextureExt;
        let refusal = |reason: String| {
            Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_clear_of_a_whole_texture: {reason}",
                self.label
            ))
        };
        let image = texture
            .vulkan_inner()
            .image()
            .ok_or_else(|| refusal("the texture has no VkImage".into()))?;
        if !texture.supports_transfer_write() {
            return Err(refusal(
                "the texture was allocated without \"copy_dst\" usage, which a clear writes it \
                 through"
                    .into(),
            ));
        }
        let format = texture.format();
        let is_depth = format.is_depth();
        if is_depth != matches!(value, WholeTextureClearedTo::Depth(_)) {
            return Err(refusal(format!(
                "{} is a {} format, and the value it is cleared to is a {}",
                format.wire_name(),
                if is_depth { "depth" } else { "color" },
                if is_depth { "color" } else { "depth" },
            )));
        }
        let every_subresource =
            every_subresource_of_aspect(streamlib_consumer_rhi::texture_aspect_to_vk(format));
        let entry = [vk::ImageMemoryBarrier2::builder()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(layout_now.as_vk())
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(every_subresource)
            .build()];
        let dependency = vk::DependencyInfo::builder()
            .image_memory_barriers(&entry)
            .build();
        // SAFETY: the command buffer is recording, which
        // `expect_recording` checked, and the image outlives the recording,
        // which holds the texture until its submission completes.
        unsafe {
            self.device
                .cmd_pipeline_barrier2(self.command_buffer, &dependency);
            match value {
                WholeTextureClearedTo::Color(color) => self.device.cmd_clear_color_image(
                    self.command_buffer,
                    image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &vk::ClearColorValue { float32: color },
                    &[every_subresource],
                ),
                WholeTextureClearedTo::Depth(depth) => self.device.cmd_clear_depth_stencil_image(
                    self.command_buffer,
                    image,
                    vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                    &vk::ClearDepthStencilValue { depth, stencil: 0 },
                    &[every_subresource],
                ),
            }
        }
        Ok(VulkanLayout::TRANSFER_DST_OPTIMAL)
    }
}
