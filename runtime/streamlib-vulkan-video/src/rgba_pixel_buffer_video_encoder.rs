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

use crate::rgb_to_nv12::SINGLE_MIP_SINGLE_LAYER_COLOR_SUBRESOURCE_RANGE;
use crate::stalled_teardown_reaper::{
    TeardownTheGpuOutlasted, hand_a_teardown_the_gpu_outlasted_to_the_reaper,
};
use crate::{
    EncodePacket, EncodeSubmission, KeptUntilTheGpuIsDoneWithIt, LONGEST_A_TEARDOWN_WAITS,
    LONGEST_AN_ENCODE_IS_WAITED_FOR, RgbaImageOnTheCodecDevice, SimpleEncoder, VideoError,
    VideoResult, VulkanVideoCodecDevice,
};

/// One RGBA canvas sized to the frames it receives, and the command buffer
/// that fills it from a pixel buffer.
pub(crate) struct RgbaCanvasFilledFromPixelBuffers {
    codec_device: Arc<dyn VulkanVideoCodecDevice>,
    /// Shared with each frame converted from it that the GPU still holds.
    image: Arc<RgbaImageOnTheCodecDevice>,
    command_pool: vk::CommandPool,
    command_buffer: vk::CommandBuffer,
    fence: vk::Fence,
    /// Whether the fence waits for a copy the queue accepted: a copy the
    /// queue refused leaves the canvas as if none was submitted.
    a_copy_was_submitted: bool,
    /// The pixel buffer the last copy the queue accepted reads, until the
    /// copy is seen to have landed.
    pixel_buffer_the_last_copy_reads: Option<KeptUntilTheGpuIsDoneWithIt>,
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
        let mut canvas = Self {
            codec_device: Arc::clone(codec_device),
            image: Arc::new(RgbaImageOnTheCodecDevice::new(codec_device, width, height)?),
            command_pool: vk::CommandPool::null(),
            command_buffer: vk::CommandBuffer::null(),
            fence: vk::Fence::null(),
            a_copy_was_submitted: false,
            pixel_buffer_the_last_copy_reads: None,
            #[cfg(test)]
            copy_submits_refused_for_a_test: 0,
        };
        unsafe {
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

    /// Let go of the pixel buffer the last copy read if that copy landed,
    /// read without waiting.
    pub(crate) fn let_go_of_the_pixel_buffer_once_its_copy_landed(&mut self) {
        if matches!(self.the_last_copy_landed_within(Duration::ZERO), Ok(true)) {
            self.pixel_buffer_the_last_copy_reads = None;
        }
    }

    /// Copy `pixel_buffer` into the canvas and leave the canvas in
    /// `SHADER_READ_ONLY_OPTIMAL`, waiting at most
    /// [`LONGEST_AN_ENCODE_IS_WAITED_FOR`] for the copy to land. The copy
    /// runs on the queue the encoder's conversions do, after any conversion
    /// still reading the canvas, which its first barrier waits for; refused
    /// while the last copy is still on the GPU. Refused after the queue took
    /// the copy — with [`VideoError::PixelBufferCopyStalled`], or for a wait
    /// the device refused — the copy may still read `pixel_buffer`, and
    /// `pixel_buffer_kept` is kept until
    /// [`Self::let_go_of_the_pixel_buffer_once_its_copy_landed`] sees it land.
    ///
    /// # Safety
    /// `pixel_buffer` is a buffer of the canvas's device that holds the
    /// canvas's rows `bytes_per_row` apart, and lives as long as
    /// `pixel_buffer_kept`.
    pub(crate) unsafe fn fill_from(
        &mut self,
        pixel_buffer: vk::Buffer,
        bytes_per_row: u64,
        pixel_buffer_kept: KeptUntilTheGpuIsDoneWithIt,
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
            .image(self.image.image())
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
            .image(self.image.image())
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
                width: self.image.width(),
                height: self.image.height(),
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
                self.image.image(),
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
            self.pixel_buffer_the_last_copy_reads = Some(pixel_buffer_kept);
        }
        if !self.the_last_copy_landed_within(LONGEST_AN_ENCODE_IS_WAITED_FOR)? {
            return Err(VideoError::PixelBufferCopyStalled {
                waited: LONGEST_AN_ENCODE_IS_WAITED_FOR,
            });
        }
        self.let_go_of_the_pixel_buffer_once_its_copy_landed();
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

impl RgbaCanvasFilledFromPixelBuffers {
    /// Everything the canvas holds, as a canvas of its own; this one is left
    /// holding nothing the GPU uses that the other does not.
    fn moved_out(&mut self) -> Self {
        Self {
            codec_device: Arc::clone(&self.codec_device),
            image: Arc::clone(&self.image),
            command_pool: std::mem::take(&mut self.command_pool),
            command_buffer: std::mem::take(&mut self.command_buffer),
            fence: std::mem::take(&mut self.fence),
            a_copy_was_submitted: std::mem::take(&mut self.a_copy_was_submitted),
            pixel_buffer_the_last_copy_reads: self.pixel_buffer_the_last_copy_reads.take(),
            #[cfg(test)]
            copy_submits_refused_for_a_test: 0,
        }
    }
}

impl TeardownTheGpuOutlasted for RgbaCanvasFilledFromPixelBuffers {
    fn the_gpu_is_done(&self) -> VideoResult<bool> {
        self.the_last_copy_landed_within(Duration::ZERO)
    }

    unsafe fn let_go_of_everything(self: Box<Self>) {
        // Its drop finds the copy landed and destroys everything at once.
        drop(self);
    }
}

impl Drop for RgbaCanvasFilledFromPixelBuffers {
    fn drop(&mut self) {
        if !matches!(
            self.the_last_copy_landed_within(LONGEST_A_TEARDOWN_WAITS),
            Ok(true)
        ) {
            tracing::error!(
                "the last pixel buffer's copy into the encoder's canvas is still on the GPU after \
                 {LONGEST_A_TEARDOWN_WAITS:?}"
            );
            hand_a_teardown_the_gpu_outlasted_to_the_reaper(
                "a video encoder's canvas".to_string(),
                Box::new(self.moved_out()),
            );
            return;
        }
        let device = self.codec_device.device();
        unsafe {
            if self.fence != vk::Fence::null() {
                device.destroy_fence(self.fence, None);
            }
            if self.command_pool != vk::CommandPool::null() {
                device.destroy_command_pool(self.command_pool, None);
            }
        }
    }
}

// SAFETY: the canvas's handles are used only through `&self` / `&mut self` of
// the encoder that owns it, one frame at a time.
unsafe impl Send for RgbaCanvasFilledFromPixelBuffers {}

const RGBA8_BYTES_PER_PIXEL: u64 = 4;

/// An RGBA8 frame in a pixel buffer another process wrote, its rows
/// `bytes_per_row` apart.
///
/// The encoder keeps all of it until the GPU is done with the frame's copy.
pub struct RgbaPixelBufferProducedInAnotherProcess {
    pub pixel_buffer: Arc<ConsumerVulkanBuffer>,
    pub bytes_per_row: u64,
    pub width: u32,
    pub height: u32,
    /// What holds the pixel buffer's surface checked out, so its producer
    /// leaves it unwritten; with `None`, the caller itself keeps the producer
    /// from writing it until the copy has landed.
    pub check_out: Option<KeptUntilTheGpuIsDoneWithIt>,
}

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

    /// Encode one RGBA8 frame and return its packet after any frame handed
    /// before it that was still in flight; otherwise as
    /// [`Self::submit_rgba_pixel_buffer`].
    pub fn encode_rgba_pixel_buffer(
        &mut self,
        produced: RgbaPixelBufferProducedInAnotherProcess,
        timestamp_ns: i64,
    ) -> VideoResult<Vec<EncodePacket>> {
        self.submit_rgba_pixel_buffer(produced, timestamp_ns)?;
        self.encoder
            .every_packet_once_every_encode_in_flight_finished()
    }

    /// Copy one RGBA8 frame into the canvas and hand it to the encoder,
    /// returning once its encode is submitted: the copy has landed, so the
    /// pixel buffer is let go of, and the packet is read back once the GPU
    /// has encoded it, as [`SimpleEncoder::take_the_finished_encodes`] reads
    /// it.
    ///
    /// Refused after the queue took the copy — as
    /// [`VideoError::PixelBufferCopyStalled`], or a wait for the copy the
    /// device refused — the copy may still read the pixel buffer. The producer
    /// leaves the pixel buffer unwritten until
    /// [`Self::the_last_pixel_buffer_copy_is_still_on_the_gpu`] says no copy
    /// is on the GPU, and the encoder keeps `produced` until
    /// [`Self::let_go_of_the_pixel_buffer_once_its_copy_landed`] after that,
    /// or the next copy.
    pub fn submit_rgba_pixel_buffer(
        &mut self,
        produced: RgbaPixelBufferProducedInAnotherProcess,
        timestamp_ns: i64,
    ) -> VideoResult<EncodeSubmission> {
        let this_entry_point = "submit_rgba_pixel_buffer";
        let RgbaPixelBufferProducedInAnotherProcess {
            ref pixel_buffer,
            bytes_per_row,
            width,
            height,
            ..
        } = produced;
        let tightest_row = u64::from(width) * RGBA8_BYTES_PER_PIXEL;
        if bytes_per_row < tightest_row || !bytes_per_row.is_multiple_of(RGBA8_BYTES_PER_PIXEL) {
            return Err(VideoError::Configuration(format!(
                "an RGBA8 pixel buffer {width} pixels wide cannot have rows {bytes_per_row} \
                 bytes apart"
            )));
        }
        if u64::from(height)
            .checked_mul(bytes_per_row)
            .is_none_or(|frame_byte_size| frame_byte_size > pixel_buffer.size())
        {
            return Err(VideoError::Configuration(format!(
                "a {width}x{height} RGBA8 frame with rows {bytes_per_row} bytes apart does not \
                 fit the {}-byte pixel buffer that carries it",
                pixel_buffer.size()
            )));
        }
        self.encoder.refuse_a_source_of_another_device(
            this_entry_point,
            "pixel buffer",
            pixel_buffer.vulkan_device().device(),
        )?;
        self.encoder
            .refuse_a_source_short_of_the_configured_picture_area(
                this_entry_point,
                width,
                height,
            )?;
        let buffer = pixel_buffer.buffer();
        let canvas = self.the_canvas_sized_for(width, height)?;
        // SAFETY: the buffer is `produced`'s, on the encoder's device, which
        // the canvas is on too, and was checked to hold the canvas's rows.
        unsafe { canvas.fill_from(buffer, bytes_per_row, Arc::new(produced)) }?;
        let canvas_image = Arc::clone(&canvas.image);
        self.encoder
            .submit_image(
                canvas_image,
                SampledImageReadLayout::ShaderReadOnlyOptimal,
                Some(timestamp_ns),
            )
            .map_err(VideoError::from)
    }

    /// The canvas of a `width` x `height` frame, the one there when it fits,
    /// and otherwise a new one replacing it. Refused while the last copy into
    /// the canvas there is still on the GPU; a conversion still reading that
    /// canvas keeps its image.
    pub(crate) fn the_canvas_sized_for(
        &mut self,
        width: u32,
        height: u32,
    ) -> VideoResult<&mut RgbaCanvasFilledFromPixelBuffers> {
        let canvas_fits = self
            .rgba_canvas
            .as_ref()
            .is_some_and(|canvas| canvas.image.width() == width && canvas.image.height() == height);
        if !canvas_fits {
            // Letting go of the canvas here would wait for the copy.
            if self.the_last_pixel_buffer_copy_is_still_on_the_gpu() {
                return Err(VideoError::PixelBufferCopyStillOnTheGpu);
            }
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

    /// Whether the GPU is done with every encode and conversion submitted and
    /// with the last pixel buffer's copy, read without waiting.
    pub fn the_gpu_is_done_with_everything_by_now(&self) -> VideoResult<bool> {
        let the_last_copy_landed = match &self.rgba_canvas {
            Some(canvas) => canvas.the_last_copy_landed_within(Duration::ZERO)?,
            None => true,
        };
        Ok(the_last_copy_landed
            && self
                .encoder
                .the_gpu_is_done_with_every_submission_by_now()?)
    }

    /// Let go of the pixel buffer a stalled copy read, and of what holds it
    /// checked out, if that copy has landed since, read without waiting.
    pub fn let_go_of_the_pixel_buffer_once_its_copy_landed(&mut self) {
        if let Some(canvas) = self.rgba_canvas.as_mut() {
            canvas.let_go_of_the_pixel_buffer_once_its_copy_landed();
        }
    }
}
