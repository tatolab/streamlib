// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Copies between images and buffers, and the refusal of an image-to-image copy that cannot be recorded.

use super::*;
use crate::vulkan::rhi::memory_and_buffers::vulkan_upload_resources::bytes_of_an_uploaded_picture;

impl RhiCommandRecorderInner {
    /// Record `vkCmdCopyImageToBuffer`. The source texture must already
    /// be in `src_layout` (typically `TRANSFER_SRC_OPTIMAL`); transition
    /// it there via [`Self::record_image_barrier`] first.
    #[tracing::instrument(level = "trace", skip(self, src, dst, region), fields(label = %self.label))]
    pub(crate) fn record_copy_image_to_buffer(
        &mut self,
        src: &Texture,
        src_layout: VulkanLayout,
        dst: &(impl VulkanBufferLike + ?Sized),
        region: ImageCopyRegion,
    ) -> Result<()> {
        self.expect_recording("record_copy_image_to_buffer")?;

        use crate::host_rhi::HostTextureExt;
        let image = src.vulkan_inner().image().ok_or_else(|| {
            Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_copy_image_to_buffer: source texture has no VkImage",
                self.label
            ))
        })?;

        let region_vk = region.to_vk();
        unsafe {
            self.device.cmd_copy_image_to_buffer(
                self.command_buffer,
                image,
                src_layout.as_vk(),
                dst.vk_buffer(),
                &[region_vk],
            );
        }
        Ok(())
    }

    /// Record `vkCmdCopyBufferToImage`. The destination texture must
    /// already be in `dst_layout` (typically `TRANSFER_DST_OPTIMAL`);
    /// transition it there via [`Self::record_image_barrier`] first.
    #[tracing::instrument(level = "trace", skip(self, src, dst, region), fields(label = %self.label))]
    pub(crate) fn record_copy_buffer_to_image(
        &mut self,
        src: &(impl VulkanBufferLike + ?Sized),
        dst: &Texture,
        dst_layout: VulkanLayout,
        region: ImageCopyRegion,
    ) -> Result<()> {
        self.expect_recording("record_copy_buffer_to_image")?;

        use crate::host_rhi::HostTextureExt;
        let image = dst.vulkan_inner().image().ok_or_else(|| {
            Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_copy_buffer_to_image: dest texture has no VkImage",
                self.label
            ))
        })?;

        let region_vk = region.to_vk();
        unsafe {
            self.device.cmd_copy_buffer_to_image(
                self.command_buffer,
                src.vk_buffer(),
                image,
                dst_layout.as_vk(),
                &[region_vk],
            );
        }
        if src.is_mapped_for_the_host() {
            self.work_known.add(WorkKnownWhileRecording::upload_of(
                bytes_of_an_uploaded_picture(dst.format(), region.width, region.height),
            ));
        }
        Ok(())
    }

    /// Record `vkCmdCopyBuffer` over the first `byte_size` bytes of both
    /// buffers.
    pub(crate) fn record_copy_buffer_to_buffer(
        &mut self,
        src: &(impl VulkanBufferLike + ?Sized),
        dst: &(impl VulkanBufferLike + ?Sized),
        byte_size: u64,
    ) -> Result<()> {
        self.record_copy_buffer_range_to_buffer(src, 0, dst, 0, byte_size)
    }

    /// Record `vkCmdCopyBuffer` of `byte_count` bytes from `src` at
    /// `src_offset` into `dst` at `dst_offset`, refused when either range
    /// runs past its buffer's end or the two ranges overlap in one buffer.
    pub(crate) fn record_copy_buffer_range_to_buffer(
        &mut self,
        src: &(impl VulkanBufferLike + ?Sized),
        src_offset: u64,
        dst: &(impl VulkanBufferLike + ?Sized),
        dst_offset: u64,
        byte_count: u64,
    ) -> Result<()> {
        self.expect_recording("record_copy_buffer_range_to_buffer")?;
        let src_end = src_offset.checked_add(byte_count);
        let dst_end = dst_offset.checked_add(byte_count);
        if src_end.is_none_or(|end| end > src.vk_buffer_size())
            || dst_end.is_none_or(|end| end > dst.vk_buffer_size())
        {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_copy_buffer_range_to_buffer: {byte_count} bytes \
                 from src byte {src_offset} into dst byte {dst_offset} exceed src ({}) or dst ({})",
                self.label,
                src.vk_buffer_size(),
                dst.vk_buffer_size(),
            )));
        }
        // VUID-vkCmdCopyBuffer-pRegions-00117: the regions of a copy within
        // one buffer must not overlap.
        if src.vk_buffer() == dst.vk_buffer()
            && src_offset < dst_offset + byte_count
            && dst_offset < src_offset + byte_count
        {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_copy_buffer_range_to_buffer: source and \
                 destination are one buffer, and bytes {src_offset}.. and {dst_offset}.. overlap",
                self.label
            )));
        }
        if byte_count == 0 {
            return Ok(());
        }
        let region = vk::BufferCopy::builder()
            .src_offset(src_offset as vk::DeviceSize)
            .dst_offset(dst_offset as vk::DeviceSize)
            .size(byte_count as vk::DeviceSize)
            .build();
        unsafe {
            self.device.cmd_copy_buffer(
                self.command_buffer,
                src.vk_buffer(),
                dst.vk_buffer(),
                &[region],
            );
        }
        if src.is_mapped_for_the_host() && !dst.is_mapped_for_the_host() {
            self.work_known
                .add(WorkKnownWhileRecording::upload_of(byte_count));
        }
        Ok(())
    }

    /// Record `vkCmdFillBuffer` setting `byte_count` bytes of `dst` from
    /// `byte_offset` to zero. Both must be multiples of 4: the command
    /// writes whole 4-byte words.
    pub(crate) fn record_zero_fill_of_buffer_words(
        &mut self,
        dst: &(impl VulkanBufferLike + ?Sized),
        byte_offset: u64,
        byte_count: u64,
    ) -> Result<()> {
        self.expect_recording("record_zero_fill_of_buffer_words")?;
        if !dst
            .buffer_usages()
            .contains(crate::core::rhi::BufferUsages::COPY_DST)
        {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_zero_fill_of_buffer_words: the buffer was \
                 created for {} only, not for copying to",
                self.label,
                dst.buffer_usages(),
            )));
        }
        if !byte_offset.is_multiple_of(4) || !byte_count.is_multiple_of(4) {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_zero_fill_of_buffer_words: offset {byte_offset} \
                 and count {byte_count} must both be multiples of 4",
                self.label
            )));
        }
        if byte_offset
            .checked_add(byte_count)
            .is_none_or(|end| end > dst.vk_buffer_size())
        {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_zero_fill_of_buffer_words: {byte_count} bytes \
                 from byte {byte_offset} exceed the buffer's {}",
                self.label,
                dst.vk_buffer_size(),
            )));
        }
        if byte_count == 0 {
            return Ok(());
        }
        // SAFETY: each precondition vkCmdFillBuffer places on its arguments is
        // checked above: the recorder is recording, `dst` was created for
        // copying to (TRANSFER_DST), the offset and count are multiples of 4,
        // the count is not zero, and the range lies inside `dst`.
        unsafe {
            self.device.cmd_fill_buffer(
                self.command_buffer,
                dst.vk_buffer(),
                byte_offset as vk::DeviceSize,
                byte_count as vk::DeviceSize,
                0,
            );
        }
        Ok(())
    }

    /// Refuse an image→image copy that cannot be recorded legally, naming
    /// why: a missing image, one image on both sides, a format or extent
    /// mismatch, a source holding nothing, or a usage forbidding the copy.
    pub(crate) fn refuse_an_image_to_image_copy_it_cannot_record(
        &self,
        source: &Texture,
        source_known_layout: VulkanLayout,
        destination: &Texture,
    ) -> Result<()> {
        if source.format() != destination.format() {
            return Err(self.refusal_of_an_image_copy_between_two_formats(source, destination));
        }
        self.refuse_an_image_to_image_copy_it_cannot_record_in_any_format(
            source,
            source_known_layout,
            destination,
        )
    }

    /// [`Self::refuse_an_image_to_image_copy_it_cannot_record`] for a copy of
    /// the texels as stored, which an sRGB-encoded format and its twin without
    /// the encoding store alike.
    #[cfg(target_os = "windows")]
    pub(crate) fn refuse_a_copy_of_stored_texels_it_cannot_record(
        &self,
        source: &Texture,
        source_known_layout: VulkanLayout,
        destination: &Texture,
    ) -> Result<()> {
        if source.format().without_its_srgb_encoding()
            != destination.format().without_its_srgb_encoding()
        {
            return Err(self.refusal_of_an_image_copy_between_two_formats(source, destination));
        }
        self.refuse_an_image_to_image_copy_it_cannot_record_in_any_format(
            source,
            source_known_layout,
            destination,
        )
    }

    fn refusal_of_an_image_copy_between_two_formats(
        &self,
        source: &Texture,
        destination: &Texture,
    ) -> Error {
        Error::GpuError(format!(
            "RhiCommandRecorder '{}': record_copy_image_to_image: source is {:?} and destination \
             is {:?}; an image copy converts nothing",
            self.label,
            source.format(),
            destination.format()
        ))
    }

    fn refuse_an_image_to_image_copy_it_cannot_record_in_any_format(
        &self,
        source: &Texture,
        source_known_layout: VulkanLayout,
        destination: &Texture,
    ) -> Result<()> {
        use crate::host_rhi::HostTextureExt;
        let refusal = |reason: String| {
            Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_copy_image_to_image: {reason}",
                self.label
            ))
        };
        let source_image = source
            .vulkan_inner()
            .image()
            .ok_or_else(|| refusal("source texture has no VkImage".into()))?;
        let destination_image = destination
            .vulkan_inner()
            .image()
            .ok_or_else(|| refusal("destination texture has no VkImage".into()))?;
        if source_image == destination_image {
            return Err(refusal(
                "source and destination are one image, which cannot be in TRANSFER_SRC and \
                 TRANSFER_DST at once"
                    .into(),
            ));
        }
        if (source.width(), source.height()) != (destination.width(), destination.height()) {
            return Err(refusal(format!(
                "source is {}x{} and destination is {}x{}; a whole-image copy needs one extent",
                source.width(),
                source.height(),
                destination.width(),
                destination.height()
            )));
        }
        if source.mip_level_count() != destination.mip_level_count() {
            return Err(refusal(format!(
                "source has {} mip levels and destination has {}; a whole-image copy copies \
                 every level onto its twin",
                source.mip_level_count(),
                destination.mip_level_count()
            )));
        }
        if source.shape() != destination.shape() {
            return Err(refusal(format!(
                "source is {:?} and destination is {:?}; a whole-image copy copies every face \
                 onto its twin",
                source.shape(),
                destination.shape()
            )));
        }
        if source_known_layout == VulkanLayout::UNDEFINED {
            return Err(refusal(
                "the source's known layout is UNDEFINED, so it holds no contents to copy".into(),
            ));
        }
        if !source.supports_transfer_read() {
            return Err(refusal(
                "the source texture was allocated without \"copy_src\" usage".into(),
            ));
        }
        if !destination.supports_transfer_write() {
            return Err(refusal(
                "the destination texture was allocated without \"copy_dst\" usage".into(),
            ));
        }
        Ok(())
    }

    /// Record a whole-image `vkCmdCopyImage`, every mip level, from `source`, already in
    /// `TRANSFER_SRC_OPTIMAL`, into `destination`, already in
    /// `TRANSFER_DST_OPTIMAL`; the caller has run
    /// [`Self::refuse_an_image_to_image_copy_it_cannot_record`].
    #[tracing::instrument(level = "trace", skip(self, source, destination), fields(label = %self.label))]
    pub(crate) fn record_copy_image_to_image_in_transfer_layouts(
        &mut self,
        source: &Texture,
        destination: &Texture,
    ) -> Result<()> {
        self.expect_recording("record_copy_image_to_image_in_transfer_layouts")?;

        use crate::host_rhi::HostTextureExt;
        let (Some(source_image), Some(destination_image)) = (
            source.vulkan_inner().image(),
            destination.vulkan_inner().image(),
        ) else {
            return Err(Error::GpuError(format!(
                "RhiCommandRecorder '{}': record_copy_image_to_image_in_transfer_layouts: a \
                 texture has no VkImage",
                self.label
            )));
        };
        // One region per mip level, each level of every face onto its twin,
        // so a chain or a cube is copied whole.
        let source_texture = source.vulkan_inner();
        let regions: Vec<vk::ImageCopy> = (0..source_texture.mip_level_count())
            .map(|level| {
                let (width, height) = source_texture.mip_level_extent(level);
                let color_layer_of_the_level = vk::ImageSubresourceLayers::builder()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .mip_level(level)
                    .base_array_layer(0)
                    .layer_count(source_texture.array_layer_count())
                    .build();
                vk::ImageCopy::builder()
                    .src_subresource(color_layer_of_the_level)
                    .src_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
                    .dst_subresource(color_layer_of_the_level)
                    .dst_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
                    .extent(vk::Extent3D {
                        width,
                        height,
                        depth: 1,
                    })
                    .build()
            })
            .collect();
        unsafe {
            self.device.cmd_copy_image(
                self.command_buffer,
                source_image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                destination_image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &regions,
            );
        }
        Ok(())
    }
}
