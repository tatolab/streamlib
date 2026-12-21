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
    /// Refused as [`Self::record_clear_of_a_texture_in_the_transfer_destination_layout`]
    /// refuses.
    #[tracing::instrument(level = "trace", skip(self, texture), fields(label = %self.label, now = ?layout_now))]
    pub(crate) fn record_clear_of_a_whole_texture(
        &mut self,
        texture: &Texture,
        layout_now: VulkanLayout,
        value: WholeTextureClearedTo,
    ) -> Result<VulkanLayout> {
        let (image, every_subresource) = self.refuse_a_clear_it_cannot_record(texture, value)?;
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
        // SAFETY: the command buffer is recording, which the refusal above
        // checked, and the image outlives the recording, which holds the
        // texture until its submission completes.
        unsafe {
            self.device
                .cmd_pipeline_barrier2(self.command_buffer, &dependency);
        }
        self.record_clear_of_a_texture_in_the_transfer_destination_layout(texture, value)?;
        Ok(VulkanLayout::TRANSFER_DST_OPTIMAL)
    }

    /// Clear every mip level of every layer of `texture` to `value`, every
    /// one of them already in `TRANSFER_DST_OPTIMAL` behind the caller's
    /// barrier, and leave them there. Refused for a texture with no image,
    /// one allocated without `copy_dst` usage, and a value of the other
    /// aspect than its format.
    #[tracing::instrument(level = "trace", skip(self, texture), fields(label = %self.label))]
    pub(crate) fn record_clear_of_a_texture_in_the_transfer_destination_layout(
        &mut self,
        texture: &Texture,
        value: WholeTextureClearedTo,
    ) -> Result<()> {
        let (image, every_subresource) = self.refuse_a_clear_it_cannot_record(texture, value)?;
        self.record_the_clear(image, every_subresource, value);
        Ok(())
    }

    /// `texture`'s image and every subresource of its aspect, refused for a
    /// recorder not recording, a texture with no image, one allocated
    /// without `copy_dst` usage, and a value of the other aspect than its
    /// format.
    fn refuse_a_clear_it_cannot_record(
        &self,
        texture: &Texture,
        value: WholeTextureClearedTo,
    ) -> Result<(vk::Image, vk::ImageSubresourceRange)> {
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
        Ok((
            image,
            every_subresource_of_aspect(streamlib_consumer_rhi::texture_aspect_to_vk(format)),
        ))
    }

    /// Clear `every_subresource` of `image`, in `TRANSFER_DST_OPTIMAL`, to
    /// `value`.
    fn record_the_clear(
        &self,
        image: vk::Image,
        every_subresource: vk::ImageSubresourceRange,
        value: WholeTextureClearedTo,
    ) {
        // SAFETY: the command buffer is recording, which the caller's refusal
        // checked, and the image outlives the recording, which holds the
        // texture until its submission completes.
        unsafe {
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
    }
}
