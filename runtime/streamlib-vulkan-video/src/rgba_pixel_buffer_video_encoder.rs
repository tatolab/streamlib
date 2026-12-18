// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Encode RGBA pixel buffers: each frame's buffer is copied into an
//! `R8G8B8A8_UNORM` image the encoder samples, the same canvas the engine
//! resolves a buffer-backed surface into.

use std::sync::Arc;
use std::time::Duration;

use streamlib_consumer_rhi::{ConsumerVulkanBuffer, SampledImageReadLayout};
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma::{self as vma, Alloc as _};

use crate::rgb_to_nv12::SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE;
use crate::{
    EncodePacket, EncodeSubmission, LONGEST_A_TEARDOWN_WAITS, LONGEST_AN_ENCODE_IS_WAITED_FOR,
    SimpleEncoder, VideoError, VideoResult, VulkanVideoCodecDevice,
};

/// One RGBA canvas sized to the frames it receives, and the command buffer
/// that fills it from a pixel buffer.
pub(crate) struct RgbaCanvasFilledFromPixelBuffers {
    codec_device: Arc<dyn VulkanVideoCodecDevice>,
    width: u32,
    height: u32,
    image: vk::Image,
    allocation: vma::Allocation,
    image_view: vk::ImageView,
    command_pool: vk::CommandPool,
    command_buffer: vk::CommandBuffer,
    fence: vk::Fence,
    /// Whether the fence waits for a copy the queue accepted: a copy the
    /// queue refused leaves the canvas as if none was submitted.
    a_copy_was_submitted: bool,
    /// How many of the next copies a test has the queue refuse.
    #[cfg(test)]
    pub(crate) copy_submits_refused_for_a_test: u32,
}

impl RgbaCanvasFilledFromPixelBuffers {
    pub(crate) fn new(
        codec_device: &Arc<dyn VulkanVideoCodecDevice>,
        width: u32,
        height: u32,
    ) -> VideoResult<Self> {
        let device = codec_device.device();
        let queue_family_index = codec_device.compute_queue().queue_family_index;
        let image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        let alloc_options = vma::AllocationOptions {
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            ..Default::default()
        };
        let (image, allocation) = {
            let _device_lock = codec_device.lock_device();
            unsafe {
                codec_device
                    .allocator()
                    .create_image(image_info, &alloc_options)
            }
            .map_err(|e| VideoError::Rhi(format!("RGBA canvas: vmaCreateImage failed: {e}")))?
        };
        let mut canvas = Self {
            codec_device: Arc::clone(codec_device),
            width,
            height,
            image,
            allocation,
            image_view: vk::ImageView::null(),
            command_pool: vk::CommandPool::null(),
            command_buffer: vk::CommandBuffer::null(),
            fence: vk::Fence::null(),
            a_copy_was_submitted: false,
            #[cfg(test)]
            copy_submits_refused_for_a_test: 0,
        };
        unsafe {
            canvas.image_view = device.create_image_view(
                &vk::ImageViewCreateInfo::builder()
                    .image(image)
                    .view_type(vk::ImageViewType::_2D)
                    .format(vk::Format::R8G8B8A8_UNORM)
                    .subresource_range(SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE),
                None,
            )?;
            canvas.command_pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::builder()
                    .queue_family_index(queue_family_index)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            canvas.command_buffer = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::builder()
                    .command_pool(canvas.command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?[0];
            canvas.fence = device.create_fence(&vk::FenceCreateInfo::builder(), None)?;
        }
        Ok(canvas)
    }

    /// Whether the last copy the queue accepted landed, waiting at most
    /// `longest_wait`; with none accepted, it has.
    pub(crate) fn the_last_copy_landed_within(&self, longest_wait: Duration) -> VideoResult<bool> {
        if !self.a_copy_was_submitted {
            return Ok(true);
        }
        let waited = unsafe {
            self.codec_device.device().wait_for_fences(
                &[self.fence],
                true,
                longest_wait.as_nanos().min(u128::from(u64::MAX)) as u64,
            )
        }?;
        Ok(waited != vk::SuccessCode::TIMEOUT)
    }

    /// Copy `pixel_buffer` into the canvas and leave the canvas in
    /// `SHADER_READ_ONLY_OPTIMAL`, waiting at most
    /// [`LONGEST_AN_ENCODE_IS_WAITED_FOR`] for the copy to land. The copy
    /// runs on the queue the encoder's conversions do, after any conversion
    /// still reading the canvas, which its first barrier waits for; refused
    /// while the last copy is still on the GPU. Refused after the queue took
    /// the copy — with [`VideoError::PixelBufferCopyStalled`], or for a wait
    /// the device refused — the copy may still read `pixel_buffer` until
    /// [`Self::the_last_copy_landed_within`] says it landed.
    pub(crate) fn fill_from(
        &mut self,
        pixel_buffer: vk::Buffer,
        bytes_per_row: u64,
    ) -> VideoResult<()> {
        if !self.the_last_copy_landed_within(Duration::ZERO)? {
            return Err(VideoError::PixelBufferCopyStillOnTheGpu);
        }
        let device = self.codec_device.device();
        let command_buffer = self.command_buffer;
        let into_transfer_destination = vk::ImageMemoryBarrier2::builder()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .src_access_mask(vk::AccessFlags2::MEMORY_READ)
            .dst_stage_mask(vk::PipelineStageFlags2::COPY)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(self.image)
            .subresource_range(SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE)
            .build();
        let into_sampled_read = vk::ImageMemoryBarrier2::builder()
            .src_stage_mask(vk::PipelineStageFlags2::COPY)
            .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
            .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
            .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
            .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(self.image)
            .subresource_range(SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE)
            .build();
        let copy_region = vk::BufferImageCopy::builder()
            .buffer_offset(0)
            .buffer_row_length((bytes_per_row / RGBA8_BYTES_PER_PIXEL) as u32)
            .buffer_image_height(0)
            .image_subresource(vk::ImageSubresourceLayers {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                mip_level: 0,
                base_array_layer: 0,
                layer_count: 1,
            })
            .image_offset(vk::Offset3D { x: 0, y: 0, z: 0 })
            .image_extent(vk::Extent3D {
                width: self.width,
                height: self.height,
                depth: 1,
            })
            .build();
        unsafe {
            device.reset_command_buffer(command_buffer, vk::CommandBufferResetFlags::empty())?;
            device.begin_command_buffer(
                command_buffer,
                &vk::CommandBufferBeginInfo::builder()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            device.cmd_pipeline_barrier2(
                command_buffer,
                &vk::DependencyInfo::builder().image_memory_barriers(&[into_transfer_destination]),
            );
            device.cmd_copy_buffer_to_image(
                command_buffer,
                pixel_buffer,
                self.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[copy_region],
            );
            device.cmd_pipeline_barrier2(
                command_buffer,
                &vk::DependencyInfo::builder().image_memory_barriers(&[into_sampled_read]),
            );
            device.end_command_buffer(command_buffer)?;
            let command_buffer_infos = [vk::CommandBufferSubmitInfo::builder()
                .command_buffer(command_buffer)
                .build()];
            let submit = vk::SubmitInfo2::builder()
                .command_buffer_infos(&command_buffer_infos)
                .build();
            device.reset_fences(&[self.fence])?;
            self.a_copy_was_submitted = false;
            self.unless_a_test_refuses_this_copy()?;
            self.codec_device.submit_to_queue(
                self.codec_device.compute_queue().queue,
                &[submit],
                self.fence,
            )?;
            self.a_copy_was_submitted = true;
        }
        if !self.the_last_copy_landed_within(LONGEST_AN_ENCODE_IS_WAITED_FOR)? {
            return Err(VideoError::PixelBufferCopyStalled {
                waited: LONGEST_AN_ENCODE_IS_WAITED_FOR,
            });
        }
        Ok(())
    }
}

impl RgbaCanvasFilledFromPixelBuffers {
    #[cfg(test)]
    fn unless_a_test_refuses_this_copy(&mut self) -> VideoResult<()> {
        if self.copy_submits_refused_for_a_test == 0 {
            return Ok(());
        }
        self.copy_submits_refused_for_a_test -= 1;
        Err(VideoError::Rhi(
            "a test refused the pixel buffer's copy".to_string(),
        ))
    }

    #[cfg(not(test))]
    fn unless_a_test_refuses_this_copy(&mut self) -> VideoResult<()> {
        Ok(())
    }
}

impl Drop for RgbaCanvasFilledFromPixelBuffers {
    fn drop(&mut self) {
        let device = self.codec_device.device();
        if self.fence != vk::Fence::null()
            && !matches!(
                self.the_last_copy_landed_within(LONGEST_A_TEARDOWN_WAITS),
                Ok(true)
            )
        {
            tracing::error!(
                "the last pixel buffer's copy into the encoder's canvas is still on the GPU after \
                 {LONGEST_A_TEARDOWN_WAITS:?}; the canvas is left as it is"
            );
            return;
        }
        unsafe {
            if self.fence != vk::Fence::null() {
                device.destroy_fence(self.fence, None);
            }
            if self.command_pool != vk::CommandPool::null() {
                device.destroy_command_pool(self.command_pool, None);
            }
            if self.image_view != vk::ImageView::null() {
                device.destroy_image_view(self.image_view, None);
            }
            self.codec_device
                .allocator()
                .destroy_image(self.image, self.allocation);
        }
    }
}

// SAFETY: the canvas's handles are used only through `&self` / `&mut self` of
// the encoder that owns it, one frame at a time.
unsafe impl Send for RgbaCanvasFilledFromPixelBuffers {}

const RGBA8_BYTES_PER_PIXEL: u64 = 4;

/// A [`SimpleEncoder`] fed imported RGBA pixel buffers.
pub struct RgbaPixelBufferVideoEncoder {
    encoder: SimpleEncoder,
    rgba_canvas: Option<RgbaCanvasFilledFromPixelBuffers>,
}

impl RgbaPixelBufferVideoEncoder {
    /// Wrap `encoder`; the RGBA canvas mints on the first frame.
    pub fn new(encoder: SimpleEncoder) -> Self {
        Self {
            encoder,
            rgba_canvas: None,
        }
    }

    /// The encode session.
    pub fn encoder(&self) -> &SimpleEncoder {
        &self.encoder
    }

    /// The encode session, to force a sync point.
    pub fn encoder_mut(&mut self) -> &mut SimpleEncoder {
        &mut self.encoder
    }

    /// Encode one RGBA8 frame held in `pixel_buffer`, rows `bytes_per_row`
    /// apart, and return its packet after any frame handed before it that
    /// was still in flight.
    ///
    /// # Safety
    /// As for [`Self::submit_rgba_pixel_buffer`].
    pub unsafe fn encode_rgba_pixel_buffer(
        &mut self,
        pixel_buffer: &ConsumerVulkanBuffer,
        bytes_per_row: u64,
        width: u32,
        height: u32,
        timestamp_ns: i64,
    ) -> VideoResult<Vec<EncodePacket>> {
        // SAFETY: the caller keeps `pixel_buffer` as this method's contract
        // says, which is the one `submit_rgba_pixel_buffer` states.
        unsafe {
            self.submit_rgba_pixel_buffer(pixel_buffer, bytes_per_row, width, height, timestamp_ns)
        }?;
        self.encoder
            .every_packet_once_every_encode_in_flight_finished()
    }

    /// Copy one RGBA8 frame held in `pixel_buffer` into the canvas and hand
    /// it to the encoder, returning once its encode is submitted: the copy
    /// has landed, so the pixel buffer is free, and the packet is read back
    /// once the GPU has encoded it, as
    /// [`SimpleEncoder::take_the_finished_encodes`] reads it.
    ///
    /// # Safety
    /// Refused after the queue took the copy — as
    /// [`VideoError::PixelBufferCopyStalled`], or a wait for the copy the
    /// device refused — the copy may still read `pixel_buffer`: refused for
    /// any reason while [`Self::the_last_pixel_buffer_copy_is_still_on_the_gpu`]
    /// says a copy is on the GPU, the caller keeps `pixel_buffer`, and the
    /// memory behind it unwritten, until it says none is.
    pub unsafe fn submit_rgba_pixel_buffer(
        &mut self,
        pixel_buffer: &ConsumerVulkanBuffer,
        bytes_per_row: u64,
        width: u32,
        height: u32,
        timestamp_ns: i64,
    ) -> VideoResult<EncodeSubmission> {
        let tightest_row = u64::from(width) * RGBA8_BYTES_PER_PIXEL;
        if bytes_per_row < tightest_row || !bytes_per_row.is_multiple_of(RGBA8_BYTES_PER_PIXEL) {
            return Err(VideoError::Configuration(format!(
                "an RGBA8 pixel buffer {width} pixels wide cannot have rows {bytes_per_row} \
                 bytes apart"
            )));
        }
        if u64::from(height) * bytes_per_row > pixel_buffer.size() {
            return Err(VideoError::Configuration(format!(
                "a {width}x{height} RGBA8 frame with rows {bytes_per_row} bytes apart does not \
                 fit the {}-byte pixel buffer that carries it",
                pixel_buffer.size()
            )));
        }
        let canvas = self.the_canvas_sized_for(width, height)?;
        canvas.fill_from(pixel_buffer.buffer(), bytes_per_row)?;
        let canvas_view = canvas.image_view;
        // SAFETY: the canvas is this encoder's, replaced only once the GPU is
        // done with every frame and destroyed only then, a frame refused
        // after its conversion reached the GPU included, as the encoder
        // holds that frame's slot until the GPU lets it go.
        unsafe {
            self.encoder.submit_image(
                canvas_view,
                SampledImageReadLayout::ShaderReadOnlyOptimal,
                width,
                height,
                Some(timestamp_ns),
            )
        }
        .map_err(VideoError::from)
    }

    /// The canvas of a `width` x `height` frame, the one there when it fits,
    /// and otherwise a new one replacing it. Refused while the canvas there
    /// is still read on the GPU: by the last copy into it, which reads the
    /// caller's pixel buffer until it lands, or by a conversion.
    pub(crate) fn the_canvas_sized_for(
        &mut self,
        width: u32,
        height: u32,
    ) -> VideoResult<&mut RgbaCanvasFilledFromPixelBuffers> {
        let canvas_fits = self
            .rgba_canvas
            .as_ref()
            .is_some_and(|canvas| canvas.width == width && canvas.height == height);
        if !canvas_fits {
            // The copy into the canvas let go of here would be left on the
            // GPU, reading the caller's buffer while the new canvas's fence
            // says nothing of it.
            if self.the_last_pixel_buffer_copy_is_still_on_the_gpu() {
                return Err(VideoError::PixelBufferCopyStillOnTheGpu);
            }
            // A conversion the GPU still holds reads the canvas let go of
            // here, so the canvas is replaced only once the GPU is done.
            self.encoder.hand_out_every_encode_in_flight_later()?;
            self.rgba_canvas = None;
            self.rgba_canvas = Some(RgbaCanvasFilledFromPixelBuffers::new(
                &self.encoder.codec_device,
                width,
                height,
            )?);
        }
        self.rgba_canvas
            .as_mut()
            .ok_or_else(|| VideoError::Rhi("the RGBA canvas did not mint".to_string()))
    }

    /// Whether the last pixel buffer's copy, as one refused with
    /// [`VideoError::PixelBufferCopyStalled`], is still on the GPU, read
    /// without waiting; a fence that cannot be read counts as still on it.
    pub fn the_last_pixel_buffer_copy_is_still_on_the_gpu(&self) -> bool {
        self.rgba_canvas.as_ref().is_some_and(|canvas| {
            !matches!(canvas.the_last_copy_landed_within(Duration::ZERO), Ok(true))
        })
    }
}

impl Drop for RgbaPixelBufferVideoEncoder {
    /// The canvas is destroyed only once the GPU is done with every frame
    /// that read it, and is left as it is otherwise.
    fn drop(&mut self) {
        if self.encoder.the_gpu_is_done_with_every_submission() {
            self.rgba_canvas = None;
        } else {
            std::mem::forget(self.rgba_canvas.take());
        }
    }
}
