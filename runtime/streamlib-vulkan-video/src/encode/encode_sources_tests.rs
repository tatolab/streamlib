// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An image its caller lets go of right after handing it to the encoder
//! lives until the GPU is done with the frame that reads it, whatever came of
//! the frame, and no longer; an image of another device is refused.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use streamlib_consumer_rhi::SampledImageReadLayout;

use crate::hardware_test_codec_device::owned_video_encode_device_on_the_first_gpu;
use crate::{Codec, RgbaImageOnTheCodecDevice, VideoError};

use super::FrameNotHandedToTheEncoder;
use super::encode_refusals_tests::wait_until_the_gpu_lets_every_frame_go;
use super::encodes_in_flight_tests::{
    ProducersWriteTimeline, RgbaPictureOnTheDevice, encoder_on, hand_over_the_view,
    submit_the_picture, timestamp_of_frame,
};
use super::source_leaked_if_let_go_of_early::SourceLeakedIfLetGoOfEarly;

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

#[test]
fn a_frames_source_is_let_go_of_only_once_the_gpu_is_done_with_the_frame() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.2, 0.4, 0.6, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let the_write = producers_write.the_write_at(1);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    let view = picture.image.view();
    let image = Arc::downgrade(&picture.image);
    let (source_kept, was_let_go_of_early) =
        SourceLeakedIfLetGoOfEarly::new(picture.image, &codec_device, the_write);
    let submitted = hand_over_the_view(&mut encoder, view, source_kept, Some(the_write), 0);

    producers_write.signal_the_write_at(1);
    let finished = encoder.wait_for_every_encode_in_flight();
    submitted.expect("the frame is handed to the encoder");
    assert!(
        !was_let_go_of_early.load(Ordering::SeqCst),
        "the source was let go of while the GPU had yet to read it"
    );
    assert_eq!(finished.len(), 1);
    assert!(finished[0].outcome.is_ok(), "{:?}", finished[0].outcome);
    assert_eq!(
        image.strong_count(),
        0,
        "the image is destroyed once its frame is done"
    );
}

/// Refused by the encode queue after its conversion reached the GPU, a frame
/// keeps its source until the conversion is done, whether the queue then
/// signals the frame's slot or refuses that too.
#[test]
fn a_source_whose_encode_was_refused_is_let_go_of_only_once_its_conversion_is_done() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    for submits_refused in [1, 2] {
        let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
        let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
        let the_write = producers_write.the_write_at(1);
        let mut encoder = encoder_on(&codec_device, Codec::H264);
        encoder.refuse_the_next_encode_queue_submits(submits_refused);
        let view = picture.image.view();
        let image = Arc::downgrade(&picture.image);
        let (source_kept, was_let_go_of_early) =
            SourceLeakedIfLetGoOfEarly::new(picture.image, &codec_device, the_write);
        let refused = hand_over_the_view(&mut encoder, view, source_kept, Some(the_write), 0);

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
            !was_let_go_of_early.load(Ordering::SeqCst),
            "{submits_refused} submits refused: the source was let go of before its conversion"
        );
        assert_eq!(
            image.strong_count(),
            0,
            "{submits_refused} submits refused: the image is destroyed once it is converted"
        );
    }
}

/// Where the slot of a frame refused after its conversion reached the GPU
/// cannot be held, nothing says when the GPU is done: the source is leaked.
#[test]
fn a_source_whose_slot_could_not_be_held_is_left_alive() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let the_write = producers_write.the_write_at(1);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    encoder.refuse_the_next_encode_queue_submits(1);
    encoder.holding_a_slot_refused_for_a_test = true;
    let view = picture.image.view();
    let image = Arc::downgrade(&picture.image);
    let (source_kept, was_let_go_of_early) =
        SourceLeakedIfLetGoOfEarly::new(picture.image, &codec_device, the_write);
    let refused = hand_over_the_view(&mut encoder, view, source_kept, Some(the_write), 0);

    producers_write.signal_the_write_at(1);
    drop(encoder);
    assert!(
        matches!(
            refused,
            Err(FrameNotHandedToTheEncoder {
                still_read_by_the_gpu: None,
                ..
            })
        ),
        "{refused:?}"
    );
    assert!(
        !was_let_go_of_early.load(Ordering::SeqCst),
        "the source was let go of before its conversion"
    );
    assert_eq!(image.strong_count(), 1, "the image is left alive");
}

/// The image is also short of the picture area, so an encoder that did not
/// see whose it is refuses it all the same, before the GPU has any work.
#[test]
fn an_image_of_another_device_is_refused_and_let_go_of() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let Some(another_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    let image_of_another_device = Arc::new(
        RgbaImageOnTheCodecDevice::new(&another_device, 16, 16).expect("an image to refuse"),
    );
    let image = Arc::downgrade(&image_of_another_device);
    let refused = encoder.submit_image(
        image_of_another_device,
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
