// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The encoder on a device a codec module owns, handed frames whose writes
//! are held back on a timeline the test signals: a submit returns before the
//! write it reads is done, nothing waits for it on the CPU, each packet is
//! read back once its encode completes and in the order its frame was
//! handed, and an encode held past the bound is reported stalled rather than
//! waited on for ever.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia_vma::{self as vma, Alloc as _};

use streamlib_consumer_rhi::SampledImageReadLayout;

use crate::hardware_test_codec_device::{
    owned_video_decode_device_on_the_first_gpu, owned_video_encode_device_on_the_first_gpu,
};
use crate::rgb_to_nv12::RgbaSourceOfAConversion;
use crate::{
    Codec, EncodeFinished, Preset, SimpleDecoder, SimpleDecoderConfig, SimpleEncoder,
    SimpleEncoderConfig, VideoError, VulkanVideoCodecDevice,
};

use super::{ENCODES_IN_FLIGHT, EncodeSubmission, TimelineValueOnTheGpu};

const PICTURE_WIDTH: u32 = 256;
const PICTURE_HEIGHT: u32 = 256;
const FRAME_INTERVAL_NS: i64 = 33_333_333;

/// How long the test holds a write back before it signals it: far longer
/// than a submit takes, so a submit that waited for the write is seen to.
const WRITE_HELD_BACK_FOR: Duration = Duration::from_millis(1_500);

/// The most a submit that does not wait for the write it reads may take.
const LONGEST_A_SUBMIT_TAKES: Duration = Duration::from_millis(500);

/// An RGBA picture on the encode device, cleared to one color and left in
/// `SHADER_READ_ONLY_OPTIMAL`.
struct RgbaPictureOnTheDevice {
    codec_device: Arc<dyn VulkanVideoCodecDevice>,
    image: vk::Image,
    allocation: vma::Allocation,
    view: vk::ImageView,
}

impl RgbaPictureOnTheDevice {
    fn cleared_to(codec_device: &Arc<dyn VulkanVideoCodecDevice>, color: [f32; 4]) -> Self {
        let device = codec_device.device();
        let image_info = vk::ImageCreateInfo::builder()
            .image_type(vk::ImageType::_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D {
                width: PICTURE_WIDTH,
                height: PICTURE_HEIGHT,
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
            .expect("an RGBA picture on the encode device")
        };
        let color_range = vk::ImageSubresourceRange {
            aspect_mask: vk::ImageAspectFlags::COLOR,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        };
        let view = unsafe {
            device.create_image_view(
                &vk::ImageViewCreateInfo::builder()
                    .image(image)
                    .view_type(vk::ImageViewType::_2D)
                    .format(vk::Format::R8G8B8A8_UNORM)
                    .subresource_range(color_range),
                None,
            )
        }
        .expect("a view of the RGBA picture");
        let compute_queue = codec_device.compute_queue();
        unsafe {
            let command_pool = device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::builder()
                        .queue_family_index(compute_queue.queue_family_index),
                    None,
                )
                .expect("a command pool");
            let command_buffer = device
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::builder()
                        .command_pool(command_pool)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )
                .expect("a command buffer")[0];
            device
                .begin_command_buffer(command_buffer, &vk::CommandBufferBeginInfo::default())
                .expect("recording begins");
            let into_transfer_destination = [vk::ImageMemoryBarrier2::builder()
                .src_stage_mask(vk::PipelineStageFlags2::NONE)
                .dst_stage_mask(vk::PipelineStageFlags2::CLEAR)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image)
                .subresource_range(color_range)
                .build()];
            device.cmd_pipeline_barrier2(
                command_buffer,
                &vk::DependencyInfo::builder().image_memory_barriers(&into_transfer_destination),
            );
            device.cmd_clear_color_image(
                command_buffer,
                image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &vk::ClearColorValue { float32: color },
                &[color_range],
            );
            let into_sampled_read = [vk::ImageMemoryBarrier2::builder()
                .src_stage_mask(vk::PipelineStageFlags2::CLEAR)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
                .dst_access_mask(vk::AccessFlags2::SHADER_SAMPLED_READ)
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image)
                .subresource_range(color_range)
                .build()];
            device.cmd_pipeline_barrier2(
                command_buffer,
                &vk::DependencyInfo::builder().image_memory_barriers(&into_sampled_read),
            );
            device
                .end_command_buffer(command_buffer)
                .expect("recording ends");
            let fence = device
                .create_fence(&vk::FenceCreateInfo::default(), None)
                .expect("a fence");
            let command_buffers = [vk::CommandBufferSubmitInfo::builder()
                .command_buffer(command_buffer)
                .build()];
            let submit = vk::SubmitInfo2::builder()
                .command_buffer_infos(&command_buffers)
                .build();
            codec_device
                .submit_to_queue(compute_queue.queue, &[submit], fence)
                .expect("the clear submits");
            device
                .wait_for_fences(&[fence], true, u64::MAX)
                .expect("the clear lands");
            device.destroy_fence(fence, None);
            device.destroy_command_pool(command_pool, None);
        }
        Self {
            codec_device: Arc::clone(codec_device),
            image,
            allocation,
            view,
        }
    }
}

impl Drop for RgbaPictureOnTheDevice {
    fn drop(&mut self) {
        let _ = self.codec_device.wait_idle();
        unsafe {
            self.codec_device
                .device()
                .destroy_image_view(self.view, None);
            self.codec_device
                .allocator()
                .destroy_image(self.image, self.allocation);
        }
    }
}

/// A timeline standing in for a producer's `produce_done`, which the test
/// signals from the CPU when it lets a held-back write land.
struct ProducersWriteTimeline {
    codec_device: Arc<dyn VulkanVideoCodecDevice>,
    timeline: vk::Semaphore,
}

impl ProducersWriteTimeline {
    fn at_zero(codec_device: &Arc<dyn VulkanVideoCodecDevice>) -> Self {
        let mut timeline_type = vk::SemaphoreTypeCreateInfo::builder()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0);
        let timeline = unsafe {
            codec_device.device().create_semaphore(
                &vk::SemaphoreCreateInfo::builder().push_next(&mut timeline_type),
                None,
            )
        }
        .expect("a timeline standing in for the producer's");
        Self {
            codec_device: Arc::clone(codec_device),
            timeline,
        }
    }

    fn the_write_at(&self, value: u64) -> TimelineValueOnTheGpu {
        TimelineValueOnTheGpu {
            timeline: self.timeline,
            value,
        }
    }

    fn signal_the_write_at(&self, value: u64) {
        let signal = vk::SemaphoreSignalInfo::builder()
            .semaphore(self.timeline)
            .value(value);
        unsafe { self.codec_device.device().signal_semaphore(&signal) }
            .expect("the held-back write lands");
    }
}

impl Drop for ProducersWriteTimeline {
    fn drop(&mut self) {
        let _ = self.codec_device.wait_idle();
        unsafe {
            self.codec_device
                .device()
                .destroy_semaphore(self.timeline, None)
        };
    }
}

fn encoder_on(codec_device: &Arc<dyn VulkanVideoCodecDevice>, codec: Codec) -> SimpleEncoder {
    SimpleEncoder::new(
        Arc::clone(codec_device),
        SimpleEncoderConfig {
            width: PICTURE_WIDTH,
            height: PICTURE_HEIGHT,
            fps: 30,
            codec,
            preset: Preset::Medium,
            streaming: true,
            idr_interval_secs: 1,
            prepend_header_to_idr: Some(true),
            ..SimpleEncoderConfig::default()
        },
    )
    .expect("an encode session on the owned device")
}

fn timestamp_of_frame(frame_index: u64) -> i64 {
    1_000_000_000 + frame_index as i64 * FRAME_INTERVAL_NS
}

/// Hand `picture` to `encoder`, its write landing once `producers_write`
/// is reached.
fn submit_the_picture(
    encoder: &mut SimpleEncoder,
    picture: &RgbaPictureOnTheDevice,
    producers_write: Option<TimelineValueOnTheGpu>,
    frame_index: u64,
) -> EncodeSubmission {
    unsafe {
        encoder.submit_rgba_source(
            &RgbaSourceOfAConversion {
                rgba_image_view: picture.view,
                rgba_image_layout: SampledImageReadLayout::ShaderReadOnlyOptimal,
                rgba_source_barrier: None,
                source_width: PICTURE_WIDTH,
                source_height: PICTURE_HEIGHT,
                producers_write,
                owned_by_another_process: None,
            },
            Some(timestamp_of_frame(frame_index)),
        )
    }
    .expect("the frame is handed to the encoder")
}

fn submits_before_the_write_it_reads_lands_and_reads_back_once_it_has(codec: Codec) {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let mut encoder = encoder_on(&codec_device, codec);

    let submit_started = Instant::now();
    let submission = submit_the_picture(
        &mut encoder,
        &picture,
        Some(producers_write.the_write_at(1)),
        0,
    );
    let submit_took = submit_started.elapsed();
    let taken_while_held_back = encoder.take_the_finished_encodes();
    std::thread::sleep(WRITE_HELD_BACK_FOR);
    let taken_still_held_back = encoder.take_the_finished_encodes();
    producers_write.signal_the_write_at(1);
    let finished = encoder.wait_for_every_encode_in_flight();

    assert!(
        submit_took < LONGEST_A_SUBMIT_TAKES,
        "{codec:?}: the submit took {submit_took:?}; it waited for the write it reads, which the \
         GPU waits for"
    );
    assert!(
        taken_while_held_back.is_empty() && taken_still_held_back.is_empty(),
        "{codec:?}: nothing is read back before the write it reads lands, and it was: \
         {taken_while_held_back:?} then {taken_still_held_back:?}"
    );
    assert_eq!(
        encoder.frames_in_flight(),
        0,
        "{codec:?}: every frame read back"
    );
    let [
        EncodeFinished {
            submission: finished_submission,
            outcome,
        },
    ] = <[EncodeFinished; 1]>::try_from(finished).expect("one frame read back");
    assert_eq!(finished_submission, submission);
    let packet = outcome.expect("the frame encodes once its write lands");
    assert!(
        packet.is_keyframe,
        "{codec:?}: the first frame opens a group"
    );
    assert!(
        packet.data.starts_with(encoder.header()),
        "{codec:?}: the first frame carries the parameter sets"
    );
    assert!(packet.data.len() > encoder.header().len());
    assert_eq!(packet.timestamp_ns, Some(timestamp_of_frame(0)));
}

#[test]
fn h264_submits_before_the_write_it_reads_lands_and_reads_back_once_it_has() {
    submits_before_the_write_it_reads_lands_and_reads_back_once_it_has(Codec::H264);
}

#[test]
fn h265_submits_before_the_write_it_reads_lands_and_reads_back_once_it_has() {
    submits_before_the_write_it_reads_lands_and_reads_back_once_it_has(Codec::H265);
}

fn every_frame_reads_back_in_the_order_it_was_handed_and_decodes(codec: Codec) {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let pictures = [
        RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]),
        RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.1, 0.7, 0.3, 1.0]),
    ];
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let mut encoder = encoder_on(&codec_device, codec);

    // A ring's worth held back, then as many again landing as they are
    // handed, so the ring wraps and every slot is used twice.
    let frame_count = ENCODES_IN_FLIGHT as u64 * 2 + 1;
    let mut submissions = Vec::new();
    let mut finished = Vec::new();
    for frame_index in 0..frame_count {
        if frame_index == ENCODES_IN_FLIGHT as u64 {
            producers_write.signal_the_write_at(ENCODES_IN_FLIGHT as u64);
        }
        let producers_write_of_the_frame = (frame_index < ENCODES_IN_FLIGHT as u64)
            .then(|| producers_write.the_write_at(frame_index + 1));
        submissions.push(submit_the_picture(
            &mut encoder,
            &pictures[frame_index as usize % pictures.len()],
            producers_write_of_the_frame,
            frame_index,
        ));
        finished.extend(encoder.take_the_finished_encodes());
    }
    finished.extend(encoder.wait_for_every_encode_in_flight());

    let read_back_in: Vec<EncodeSubmission> = finished
        .iter()
        .map(|encode_finished| encode_finished.submission)
        .collect();
    assert_eq!(
        read_back_in, submissions,
        "{codec:?}: every frame is read back once, in the order it was handed"
    );
    let packets: Vec<_> = finished
        .into_iter()
        .map(|encode_finished| encode_finished.outcome.expect("every frame encodes"))
        .collect();
    let timestamps: Vec<_> = packets.iter().map(|packet| packet.timestamp_ns).collect();
    let handed_timestamps: Vec<_> = (0..frame_count)
        .map(|frame_index| Some(timestamp_of_frame(frame_index)))
        .collect();
    assert_eq!(
        timestamps, handed_timestamps,
        "{codec:?}: each packet keeps its frame's timestamp"
    );
    assert!(
        packets[0].is_keyframe,
        "{codec:?}: the stream opens a group"
    );

    let Some(decode_device) = owned_video_decode_device_on_the_first_gpu() else {
        return;
    };
    let mut decoder = SimpleDecoder::new(
        decode_device,
        SimpleDecoderConfig {
            codec,
            ..SimpleDecoderConfig::default()
        },
    )
    .expect("a decoder on the owned device");
    let mut pictures_decoded = 0;
    for packet in &packets {
        pictures_decoded += decoder
            .feed(&packet.data)
            .expect("each access unit decodes")
            .len();
    }
    assert_eq!(
        pictures_decoded,
        packets.len(),
        "{codec:?}: every access unit decodes to a picture"
    );
}

#[test]
fn h264_every_frame_reads_back_in_the_order_it_was_handed_and_decodes() {
    every_frame_reads_back_in_the_order_it_was_handed_and_decodes(Codec::H264);
}

#[test]
fn h265_every_frame_reads_back_in_the_order_it_was_handed_and_decodes() {
    every_frame_reads_back_in_the_order_it_was_handed_and_decodes(Codec::H265);
}

#[test]
fn an_encode_held_past_the_bound_is_reported_stalled_instead_of_waited_on() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    let submission = submit_the_picture(
        &mut encoder,
        &picture,
        Some(producers_write.the_write_at(1)),
        0,
    );

    let bound = Duration::from_millis(300);
    let (answered, answer) = mpsc::channel();
    let waiting = std::thread::spawn(move || {
        let finished = encoder.wait_for_every_encode_in_flight_at_most(bound);
        let _ = answered.send(finished);
        encoder
    });
    let finished = answer.recv_timeout(bound * 20);
    // Let the held-back write land, so a wait that never gave up ends and
    // the encoder tears down.
    producers_write.signal_the_write_at(1);
    let encoder = waiting.join().expect("the waiting thread ends");
    let finished = finished.expect("the wait for a held-back encode gave up at its bound");

    assert_eq!(finished.len(), 1, "the stalled frame is reported once");
    assert_eq!(finished[0].submission, submission);
    assert!(
        matches!(
            finished[0].outcome,
            Err(VideoError::EncodeStalled {
                submission_number: 0,
                waited,
            }) if waited >= bound
        ),
        "the frame is reported stalled after the bound: {:?}",
        finished[0].outcome
    );
    assert_eq!(
        encoder.frames_in_flight(),
        0,
        "the stalled frame is let go of"
    );
}
