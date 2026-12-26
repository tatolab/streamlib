// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The copy of a pixel buffer into the encoder's RGBA canvas: a copy the
//! queue refuses leaves the canvas ready for the next, and a copy held
//! behind a conversion still waiting on the GPU is reported stalled and
//! read until it lands.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma::{self as vma, Alloc as _};

use crate::hardware_test_codec_device::owned_video_encode_device_on_the_first_gpu;
use crate::rgba_pixel_buffer_video_encoder::RgbaCanvasFilledFromPixelBuffers;
use crate::{Codec, RgbaPixelBufferVideoEncoder, VideoError, VideoResult, VulkanVideoCodecDevice};

use super::encode_stalls_tests::{
    LONG_ENOUGH_FOR_THE_REAPER_TO_READ_IT, wait_until_the_reaper_let_go,
};
use super::encodes_in_flight_tests::{
    PICTURE_HEIGHT, PICTURE_WIDTH, ProducersWriteTimeline, RgbaPictureOnTheDevice, encoder_on,
    submit_the_picture,
};
use super::source_leaked_if_let_go_of_early::SourceLeakedIfLetGoOfEarly;

const BYTES_PER_ROW: u64 = PICTURE_WIDTH as u64 * 4;

/// The longest a test polls for the GPU to let go of what it held.
const LONGEST_THE_GPU_TAKES_TO_LET_GO: Duration = Duration::from_secs(10);

/// A pixel buffer on the encode device holding one RGBA8 picture.
struct PixelBufferOnTheDevice {
    codec_device: Arc<dyn VulkanVideoCodecDevice>,
    buffer: vk::Buffer,
    allocation: vma::Allocation,
}

// SAFETY: the handles are only read through `&self` and destroyed on drop.
unsafe impl Send for PixelBufferOnTheDevice {}
unsafe impl Sync for PixelBufferOnTheDevice {}

impl PixelBufferOnTheDevice {
    fn new(codec_device: &Arc<dyn VulkanVideoCodecDevice>) -> Arc<Self> {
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
        Arc::new(Self {
            codec_device: Arc::clone(codec_device),
            buffer,
            allocation,
        })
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

/// Copy `pixel_buffer` into `canvas`, which keeps a reference to it.
fn fill_the_canvas_from(
    canvas: &mut RgbaCanvasFilledFromPixelBuffers,
    pixel_buffer: &Arc<PixelBufferOnTheDevice>,
) -> VideoResult<()> {
    // SAFETY: the buffer is on the canvas's device, holds a picture of the
    // canvas's extent, and lives as long as `pixel_buffer`.
    unsafe { canvas.fill_from(pixel_buffer.buffer, BYTES_PER_ROW, pixel_buffer.clone()) }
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
    let refused = fill_the_canvas_from(&mut canvas, &pixel_buffer);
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
    fill_the_canvas_from(&mut canvas, &pixel_buffer).expect("the next copy is taken");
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
    let stalled = fill_the_canvas_from(&mut canvas, &pixel_buffer);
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
    let refused = fill_the_canvas_from(&mut canvas, &pixel_buffer);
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
    fill_the_canvas_from(&mut canvas, &pixel_buffer).expect("a copy is taken once the last landed");
    let _ = encoder.wait_for_every_encode_in_flight();
}

/// A frame of another size is refused while the copy into the canvas there
/// is still on the GPU, rather than leaving that copy reading the caller's
/// buffer behind a new canvas that says nothing of it.
#[test]
fn a_canvas_is_not_replaced_while_a_stalled_copy_into_it_is_on_the_gpu() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.2, 0.4, 0.6, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let pixel_buffer = PixelBufferOnTheDevice::new(&codec_device);
    // Another session's conversion holds the shared compute queue, so the
    // copy stalls while this encoder has no frame of its own in flight.
    let mut holding_the_queue = encoder_on(&codec_device, Codec::H264);
    let mut encoder = RgbaPixelBufferVideoEncoder::new(encoder_on(&codec_device, Codec::H264));
    submit_the_picture(
        &mut holding_the_queue,
        &picture,
        Some(producers_write.the_write_at(1)),
        0,
    );
    let stalled = fill_the_canvas_from(
        encoder
            .the_canvas_sized_for(PICTURE_WIDTH, PICTURE_HEIGHT)
            .expect("the first canvas"),
        &pixel_buffer,
    );
    assert!(
        matches!(stalled, Err(VideoError::PixelBufferCopyStalled { .. })),
        "the copy is reported stalled: {stalled:?}"
    );

    let resizing = Instant::now();
    let refused = encoder
        .the_canvas_sized_for(PICTURE_WIDTH + 16, PICTURE_HEIGHT + 16)
        .map(|_| ());
    assert!(
        matches!(refused, Err(VideoError::PixelBufferCopyStillOnTheGpu)),
        "the canvas the copy writes is kept: {refused:?}"
    );
    assert!(
        resizing.elapsed() < Duration::from_secs(1),
        "the refusal waits for nothing"
    );
    assert!(encoder.the_last_pixel_buffer_copy_is_still_on_the_gpu());

    producers_write.signal_the_write_at(1);
    let polling_since = Instant::now();
    while encoder.the_last_pixel_buffer_copy_is_still_on_the_gpu() {
        assert!(polling_since.elapsed() < LONGEST_THE_GPU_TAKES_TO_LET_GO);
        std::thread::sleep(Duration::from_millis(5));
    }
    encoder
        .the_canvas_sized_for(PICTURE_WIDTH + 16, PICTURE_HEIGHT + 16)
        .expect("the canvas is replaced once the copy landed");
    let _ = holding_the_queue.wait_for_every_encode_in_flight();
}

/// A pixel buffer only the canvas keeps while the copy reading it is stalled
/// lives until the copy lands, and no longer.
#[test]
fn a_pixel_buffer_is_let_go_of_only_once_the_stalled_copy_reading_it_landed() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.2, 0.4, 0.6, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let the_write = producers_write.the_write_at(1);
    let mut holding_the_queue = encoder_on(&codec_device, Codec::H264);
    let mut canvas =
        RgbaCanvasFilledFromPixelBuffers::new(&codec_device, PICTURE_WIDTH, PICTURE_HEIGHT)
            .expect("an RGBA canvas");
    submit_the_picture(&mut holding_the_queue, &picture, Some(the_write), 0);
    let pixel_buffer = PixelBufferOnTheDevice::new(&codec_device);
    let buffer = pixel_buffer.buffer;
    let let_go_of = Arc::downgrade(&pixel_buffer);
    let (pixel_buffer_kept, was_let_go_of_early) =
        SourceLeakedIfLetGoOfEarly::new(pixel_buffer, &producers_write, the_write.value);
    // SAFETY: the buffer is on the canvas's device, holds a picture of the
    // canvas's extent, and lives as long as `pixel_buffer_kept`.
    let stalled = unsafe { canvas.fill_from(buffer, BYTES_PER_ROW, pixel_buffer_kept) };

    producers_write.signal_the_write_at(1);
    let landed = canvas.the_last_copy_landed_within(LONGEST_THE_GPU_TAKES_TO_LET_GO);
    canvas.let_go_of_the_pixel_buffer_once_its_copy_landed();
    let _ = holding_the_queue.wait_for_every_encode_in_flight();
    assert!(
        matches!(stalled, Err(VideoError::PixelBufferCopyStalled { .. })),
        "the copy is reported stalled: {stalled:?}"
    );
    assert!(
        !was_let_go_of_early.load(Ordering::SeqCst),
        "the pixel buffer was let go of before the copy read it"
    );
    assert!(landed.expect("the fence reads"));
    assert_eq!(
        let_go_of.strong_count(),
        0,
        "the pixel buffer is destroyed once its copy landed"
    );
}

/// A canvas torn down while its copy is still on the GPU leaves the pixel
/// buffer the copy reads alive until the copy landed, and no longer.
#[test]
fn a_canvas_torn_down_behind_a_stalled_copy_keeps_its_pixel_buffer_until_the_copy_landed() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let holders_of_the_device = Arc::strong_count(&codec_device);
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.2, 0.4, 0.6, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let the_write = producers_write.the_write_at(1);
    let mut holding_the_queue = encoder_on(&codec_device, Codec::H264);
    let mut canvas =
        RgbaCanvasFilledFromPixelBuffers::new(&codec_device, PICTURE_WIDTH, PICTURE_HEIGHT)
            .expect("an RGBA canvas");
    submit_the_picture(&mut holding_the_queue, &picture, Some(the_write), 0);
    let pixel_buffer = PixelBufferOnTheDevice::new(&codec_device);
    let buffer = pixel_buffer.buffer;
    let let_go_of = Arc::downgrade(&pixel_buffer);
    let (pixel_buffer_kept, was_let_go_of_early) =
        SourceLeakedIfLetGoOfEarly::new(pixel_buffer, &producers_write, the_write.value);
    // SAFETY: the buffer is on the canvas's device, holds a picture of the
    // canvas's extent, and lives as long as `pixel_buffer_kept`.
    let stalled = unsafe { canvas.fill_from(buffer, BYTES_PER_ROW, pixel_buffer_kept) };
    drop(canvas);
    std::thread::sleep(LONG_ENOUGH_FOR_THE_REAPER_TO_READ_IT);
    let pixel_buffers_alive_while_held_back = let_go_of.strong_count();
    let let_go_of_while_held_back = was_let_go_of_early.load(Ordering::SeqCst);

    producers_write.signal_the_write_at(1);
    let _ = holding_the_queue.wait_for_every_encode_in_flight();
    assert!(
        matches!(stalled, Err(VideoError::PixelBufferCopyStalled { .. })),
        "the copy is reported stalled: {stalled:?}"
    );
    assert!(
        !let_go_of_while_held_back,
        "the teardown let go of the pixel buffer before the copy read it"
    );
    assert_eq!(
        pixel_buffers_alive_while_held_back, 1,
        "the pixel buffer is left alive while the copy has yet to read it"
    );
    wait_until_the_reaper_let_go("the pixel buffer is destroyed once its copy landed", || {
        let_go_of.strong_count() == 0
    });
    assert!(!was_let_go_of_early.load(Ordering::SeqCst));
    drop((holding_the_queue, producers_write, picture));
    wait_until_the_reaper_let_go("nothing of the canvas still holds its device", || {
        Arc::strong_count(&codec_device) == holders_of_the_device
    });
}
