// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The copy of a pixel buffer into the encoder's RGBA canvas: a copy the
//! queue refuses leaves the canvas ready for the next, and a copy held
//! behind a conversion still waiting on the GPU is reported stalled and
//! read until it lands.

use std::sync::Arc;
use std::time::{Duration, Instant};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma::{self as vma, Alloc as _};

use crate::hardware_test_codec_device::owned_video_encode_device_on_the_first_gpu;
use crate::rgba_pixel_buffer_video_encoder::RgbaCanvasFilledFromPixelBuffers;
use crate::{Codec, VideoError, VulkanVideoCodecDevice};

use super::encodes_in_flight_tests::{
    PICTURE_HEIGHT, PICTURE_WIDTH, ProducersWriteTimeline, RgbaPictureOnTheDevice, encoder_on,
    submit_the_picture,
};

const BYTES_PER_ROW: u64 = PICTURE_WIDTH as u64 * 4;

/// The longest a test polls for the GPU to let go of what it held.
const LONGEST_THE_GPU_TAKES_TO_LET_GO: Duration = Duration::from_secs(10);

/// A pixel buffer on the encode device holding one RGBA8 picture.
struct PixelBufferOnTheDevice {
    codec_device: Arc<dyn VulkanVideoCodecDevice>,
    buffer: vk::Buffer,
    allocation: vma::Allocation,
}

impl PixelBufferOnTheDevice {
    fn new(codec_device: &Arc<dyn VulkanVideoCodecDevice>) -> Self {
        let buffer_info = vk::BufferCreateInfo::builder()
            .size(BYTES_PER_ROW * u64::from(PICTURE_HEIGHT))
            .usage(vk::BufferUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE);
        let alloc_options = vma::AllocationOptions {
            required_flags: vk::MemoryPropertyFlags::DEVICE_LOCAL,
            ..Default::default()
        };
        let _device_lock = codec_device.lock_device();
        let (buffer, allocation) = unsafe {
            codec_device
                .allocator()
                .create_buffer(buffer_info, &alloc_options)
        }
        .expect("a pixel buffer on the encode device");
        Self {
            codec_device: Arc::clone(codec_device),
            buffer,
            allocation,
        }
    }
}

impl Drop for PixelBufferOnTheDevice {
    fn drop(&mut self) {
        let _device_lock = self.codec_device.lock_device();
        unsafe {
            self.codec_device
                .allocator()
                .destroy_buffer(self.buffer, self.allocation);
        }
    }
}

#[test]
fn a_copy_the_queue_refuses_leaves_the_canvas_ready_for_the_next() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let pixel_buffer = PixelBufferOnTheDevice::new(&codec_device);
    let mut canvas =
        RgbaCanvasFilledFromPixelBuffers::new(&codec_device, PICTURE_WIDTH, PICTURE_HEIGHT)
            .expect("an RGBA canvas");
    canvas.copy_submits_refused_for_a_test = 1;
    let refused = canvas.fill_from(pixel_buffer.buffer, BYTES_PER_ROW);
    assert!(
        matches!(&refused, Err(VideoError::Rhi(why)) if why.contains("a test refused")),
        "the queue refused the copy: {refused:?}"
    );
    assert!(
        canvas
            .the_last_copy_landed_within(Duration::ZERO)
            .expect("the fence reads"),
        "no copy the queue refused is waited for"
    );
    canvas
        .fill_from(pixel_buffer.buffer, BYTES_PER_ROW)
        .expect("the next copy is taken");
    let dropping = Instant::now();
    drop(canvas);
    assert!(
        dropping.elapsed() < Duration::from_secs(1),
        "the canvas waits for no copy that never reached the queue"
    );
}

#[test]
fn a_copy_held_behind_a_waiting_conversion_is_read_until_it_lands() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.2, 0.4, 0.6, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let pixel_buffer = PixelBufferOnTheDevice::new(&codec_device);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    let mut canvas =
        RgbaCanvasFilledFromPixelBuffers::new(&codec_device, PICTURE_WIDTH, PICTURE_HEIGHT)
            .expect("an RGBA canvas");
    // The conversion waits on the shared compute queue for a write not yet
    // signaled, and the copy, ordered after every command before it there,
    // waits behind it.
    submit_the_picture(
        &mut encoder,
        &picture,
        Some(producers_write.the_write_at(1)),
        0,
    );
    let stalled = canvas.fill_from(pixel_buffer.buffer, BYTES_PER_ROW);
    assert!(
        matches!(stalled, Err(VideoError::PixelBufferCopyStalled { .. })),
        "the copy is reported stalled: {stalled:?}"
    );
    assert!(
        !canvas
            .the_last_copy_landed_within(Duration::ZERO)
            .expect("the fence reads"),
        "the stalled copy still reads the pixel buffer"
    );
    let refused = canvas.fill_from(pixel_buffer.buffer, BYTES_PER_ROW);
    assert!(
        matches!(refused, Err(VideoError::PixelBufferCopyStillOnTheGpu)),
        "no copy is recorded over one still on the GPU: {refused:?}"
    );

    producers_write.signal_the_write_at(1);
    assert!(
        canvas
            .the_last_copy_landed_within(LONGEST_THE_GPU_TAKES_TO_LET_GO)
            .expect("the fence reads"),
        "the copy lands once the conversion before it runs"
    );
    canvas
        .fill_from(pixel_buffer.buffer, BYTES_PER_ROW)
        .expect("a copy is taken once the last landed");
    let _ = encoder.wait_for_every_encode_in_flight();
}
