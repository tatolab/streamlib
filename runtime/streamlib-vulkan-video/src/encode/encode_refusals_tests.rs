// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The encoder whose encode queue refuses a frame after its conversion
//! reached the GPU: the refusal names what the GPU still reads, the frame
//! keeps its slot until the GPU is done with it, and a slot freed after
//! even the queue's signal was refused waits for nothing the encoder's
//! timeline never reaches.

use std::time::{Duration, Instant};

use streamlib_consumer_rhi::{SampledImageReadLayout, VulkanLayout};
use vulkanalia::prelude::v1_4::*;

use crate::hardware_test_codec_device::owned_video_encode_device_on_the_first_gpu;
use crate::rgb_to_nv12::RgbaSourceOfAConversion;
use crate::{Codec, FrameType, SimpleEncoder, VideoError};

use super::encodes_in_flight_tests::{
    PICTURE_HEIGHT, PICTURE_WIDTH, ProducersWriteTimeline, RgbaPictureOnTheDevice, encoder_on,
    submit_the_picture, timestamp_of_frame,
};
use super::{
    ENCODES_IN_FLIGHT, EncodeSubmission, FrameNotHandedToTheEncoder, SourceStillReadByTheGpu,
    TimelineValueOnTheGpu,
};

/// The longest a test polls for the GPU to let go of what it held.
const LONGEST_THE_GPU_TAKES_TO_LET_GO: Duration = Duration::from_secs(10);

/// How long a test lets the encoder wait for the frame after the refusals.
const LONGEST_THE_NEXT_FRAME_IS_WAITED_FOR: Duration = Duration::from_secs(2);

fn submit_refused(
    encoder: &mut SimpleEncoder,
    picture: &RgbaPictureOnTheDevice,
    producers_write: Option<TimelineValueOnTheGpu>,
    frame_index: u64,
) -> Result<EncodeSubmission, FrameNotHandedToTheEncoder> {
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
}

fn wait_until_the_gpu_lets_every_frame_go(encoder: &mut SimpleEncoder) {
    let polling_since = Instant::now();
    while encoder.first_frame_the_gpu_still_holds().is_some() {
        assert!(
            encoder.take_the_finished_encodes().is_empty(),
            "a frame refused is not handed out again"
        );
        assert!(
            polling_since.elapsed() < LONGEST_THE_GPU_TAKES_TO_LET_GO,
            "the GPU lets the refused frames go once their conversions are done"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_frame_refused_after_its_conversion_keeps_its_slot_until_the_conversion_is_done() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    encoder.refuse_the_next_encode_queue_submits(1);

    let refused = submit_refused(
        &mut encoder,
        &picture,
        Some(producers_write.the_write_at(1)),
        0,
    );
    let Err(FrameNotHandedToTheEncoder {
        why: VideoError::Rhi(_),
        still_read_by_the_gpu:
            Some(SourceStillReadByTheGpu {
                submission,
                source_left_in,
            }),
    }) = refused
    else {
        panic!("the refusal names the frame the GPU still reads: {refused:?}");
    };
    assert_eq!(
        source_left_in,
        VulkanLayout::from(SampledImageReadLayout::ShaderReadOnlyOptimal)
    );
    assert_eq!(encoder.frames_in_flight(), 1, "the frame keeps its slot");
    assert_eq!(encoder.first_frame_the_gpu_still_holds(), Some(submission));

    // The conversion waits for a write held back, so the GPU still reads
    // the source however often the encoder looks.
    std::thread::sleep(Duration::from_millis(200));
    assert!(encoder.take_the_finished_encodes().is_empty());
    assert_eq!(
        encoder.first_frame_the_gpu_still_holds(),
        Some(submission),
        "the frame is held until its conversion is done"
    );

    producers_write.signal_the_write_at(1);
    wait_until_the_gpu_lets_every_frame_go(&mut encoder);
    assert_eq!(encoder.frames_in_flight(), 0);

    submit_the_picture(&mut encoder, &picture, None, 1);
    let finished = encoder.wait_for_every_encode_in_flight();
    let packet = finished[0]
        .outcome
        .as_ref()
        .expect("the frame after the refusal encodes");
    assert_eq!(
        packet.frame_type,
        FrameType::Idr,
        "the frame after a refused one opens a group"
    );
}

#[test]
fn a_slot_freed_after_the_queue_refused_even_its_signal_waits_for_nothing_never_signaled() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    // Each frame's encode submit and the signal-only submit that holds its
    // slot are refused, so nothing ever signals the encoder's timeline.
    encoder.refuse_the_next_encode_queue_submits(2 * ENCODES_IN_FLIGHT as u32);
    for frame_index in 0..ENCODES_IN_FLIGHT as u64 {
        let refused = submit_refused(&mut encoder, &picture, None, frame_index);
        assert!(
            matches!(
                refused,
                Err(FrameNotHandedToTheEncoder {
                    still_read_by_the_gpu: Some(_),
                    ..
                })
            ),
            "{refused:?}"
        );
    }
    wait_until_the_gpu_lets_every_frame_go(&mut encoder);

    // The next frame takes the first slot again.
    submit_the_picture(&mut encoder, &picture, None, ENCODES_IN_FLIGHT as u64);
    let finished =
        encoder.wait_for_every_encode_in_flight_at_most(LONGEST_THE_NEXT_FRAME_IS_WAITED_FOR);
    let encoded = finished.len() == 1 && finished[0].outcome.is_ok();
    if !encoded {
        // Release whatever waits on the timeline, so the failure ends.
        let past_every_value = vk::SemaphoreSignalInfo::builder()
            .semaphore(
                encoder
                    .the_encodes_in_flight()
                    .expect("a ring")
                    .encoded_at(0)
                    .timeline,
            )
            .value(1 << 32);
        let _ = unsafe { codec_device.device().signal_semaphore(&past_every_value) };
    }
    assert!(
        encoded,
        "the frame in a slot freed after the double refusal encodes: {:?}",
        finished
            .iter()
            .map(|f| f.outcome.as_ref().map(|p| p.frame_type))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        finished[0].outcome.as_ref().map(|p| p.frame_type).ok(),
        Some(FrameType::Idr)
    );
}
