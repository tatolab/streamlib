// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An image its caller lets go of right after handing it to the encoder
//! lives until the GPU is done with the frame that reads it, whatever came of
//! the frame, and no longer; an image of another device is refused.

use std::sync::Arc;

use streamlib_consumer_rhi::SampledImageReadLayout;

use crate::hardware_test_codec_device::owned_video_encode_device_on_the_first_gpu;
use crate::{Codec, VideoError};

use super::FrameNotHandedToTheEncoder;
use super::encode_refusals_tests::wait_until_the_gpu_lets_every_frame_go;
use super::encodes_in_flight_tests::{
    ProducersWriteTimeline, RgbaPictureOnTheDevice, encoder_on, hand_over_the_picture,
    submit_the_picture, timestamp_of_frame,
};

#[test]
fn an_image_let_go_of_right_after_its_submit_lives_until_its_frame_is_done() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let held_back = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.2, 0.4, 0.6, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    // Another session's conversion holds the shared compute queue, so the
    // image's own conversion has not begun when its caller lets go of it.
    let mut holding_the_queue = encoder_on(&codec_device, Codec::H264);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    submit_the_picture(
        &mut holding_the_queue,
        &held_back,
        Some(producers_write.the_write_at(1)),
        0,
    );
    let image = Arc::downgrade(&picture.image);
    let submitted = encoder.submit_image(
        picture.image,
        SampledImageReadLayout::ShaderReadOnlyOptimal,
        Some(timestamp_of_frame(0)),
    );
    let alive_while_the_gpu_reads_it = image.strong_count() > 0;

    producers_write.signal_the_write_at(1);
    let _ = holding_the_queue.wait_for_every_encode_in_flight();
    let finished = encoder.wait_for_every_encode_in_flight();
    let submission = submitted.expect("the image is handed to the encoder");
    assert!(
        alive_while_the_gpu_reads_it,
        "the image was destroyed under the conversion reading it"
    );
    assert_eq!(finished.len(), 1);
    assert_eq!(finished[0].submission, submission);
    assert!(
        finished[0].outcome.is_ok(),
        "the frame encodes: {:?}",
        finished[0].outcome
    );
    assert_eq!(
        image.strong_count(),
        0,
        "the image is let go of once its frame is done"
    );
}

/// Refused by the encode queue after its conversion reached the GPU, a frame
/// keeps its image until the conversion is done, whether the queue then
/// signals the frame's slot or refuses that too.
#[test]
fn an_image_let_go_of_after_its_encode_was_refused_lives_until_its_conversion_is_done() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    for submits_refused in [1, 2] {
        let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
        let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
        let mut encoder = encoder_on(&codec_device, Codec::H264);
        encoder.refuse_the_next_encode_queue_submits(submits_refused);
        let refused = hand_over_the_picture(
            &mut encoder,
            &picture,
            Some(producers_write.the_write_at(1)),
            0,
        );
        let image = Arc::downgrade(&picture.image);
        drop(picture);
        let alive_while_the_gpu_reads_it = image.strong_count() > 0;

        producers_write.signal_the_write_at(1);
        wait_until_the_gpu_lets_every_frame_go(&mut encoder);
        assert!(
            matches!(
                refused,
                Err(FrameNotHandedToTheEncoder {
                    still_read_by_the_gpu: Some(_),
                    ..
                })
            ),
            "{submits_refused} submits refused: {refused:?}"
        );
        assert!(
            alive_while_the_gpu_reads_it,
            "{submits_refused} submits refused: the image was destroyed under its conversion"
        );
        assert_eq!(
            image.strong_count(),
            0,
            "{submits_refused} submits refused: the image is let go of once it is converted"
        );
    }
}

#[test]
fn an_image_of_another_device_is_refused_and_let_go_of() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let Some(another_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    let picture = RgbaPictureOnTheDevice::cleared_to(&another_device, [0.8, 0.2, 0.1, 1.0]);
    let image = Arc::downgrade(&picture.image);
    let refused = encoder.submit_image(
        picture.image,
        SampledImageReadLayout::ShaderReadOnlyOptimal,
        Some(timestamp_of_frame(0)),
    );
    assert!(
        matches!(
            &refused,
            Err(FrameNotHandedToTheEncoder {
                why: VideoError::Configuration(why),
                still_read_by_the_gpu: None,
            }) if why.contains("another Vulkan device")
        ),
        "{refused:?}"
    );
    assert_eq!(encoder.frames_in_flight(), 0);
    assert_eq!(
        image.strong_count(),
        0,
        "nothing keeps an image no frame reads"
    );
}
