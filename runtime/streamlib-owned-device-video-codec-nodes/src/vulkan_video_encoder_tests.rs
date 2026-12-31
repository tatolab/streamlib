// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::VideoCodecNodeIdentity;
use crate::encoded_video_publication::{EncodedVideoAccessUnit, EncodedVideoOutputPort};
use crate::figures_of_video_coding::FiguresOfAVideoEncoder;
use crate::figures_of_video_coding::tests::WhatANodeShowed;
use crate::video_encode_on_a_device::{VideoEncodeAnswer, VideoFrameEncodeOutcome};
use crate::video_frames_on_the_gpu::VideoFrameEncoded;
use crate::vulkan_video_encoder::{EncodeAnswersOfTheHost, a_sync_point_is_still_asked_for};

/// A sync point asked for is taken by the frame that reached the GPU, so
/// the stream returns to its groups after one recovery.
#[test]
fn a_frame_on_the_gpu_takes_the_sync_point_asked_for() {
    let submitted = Ok(VideoFrameEncodeOutcome::Submitted);
    assert!(!a_sync_point_is_still_asked_for(true, Some(&submitted)));
    assert!(!a_sync_point_is_still_asked_for(false, Some(&submitted)));
}

/// A frame that did not reach the GPU leaves the request for the next.
#[test]
fn a_frame_refused_or_skipped_leaves_the_sync_point_asked_for() {
    for not_on_the_gpu in [
        Ok(VideoFrameEncodeOutcome::NotCheckedOut),
        Ok(VideoFrameEncodeOutcome::DiscardedWithoutASession),
        Err("the encode failed".to_owned()),
    ] {
        assert!(a_sync_point_is_still_asked_for(true, Some(&not_on_the_gpu)));
    }
    assert!(a_sync_point_is_still_asked_for(true, None));
}

/// A port that takes every write.
struct PortTakingEveryWrite;

impl EncodedVideoOutputPort for PortTakingEveryWrite {
    fn set_stream_facts(&self, _family: &str, _stream_facts_json: &str) -> Result<(), String> {
        Ok(())
    }

    fn write(&self, _: &[u8], _: i64, _: bool) -> Result<(), String> {
        Ok(())
    }
}

fn answer(
    the_frame_sent: Option<Result<VideoFrameEncodeOutcome, String>>,
    frames_not_encoded: Vec<String>,
) -> VideoEncodeAnswer {
    VideoEncodeAnswer {
        the_frame_sent,
        frames_encoded: Vec::new(),
        frames_not_encoded,
        frames_in_flight: 0,
    }
}

/// The node asks for a sync point after a frame not encoded, the next frame
/// on the GPU takes it, and a frame not encoded in that same answer asks for
/// one again.
#[test]
fn the_answer_to_a_frame_on_the_gpu_takes_the_sync_point_and_a_later_refusal_asks_again() {
    let mut answers = EncodeAnswersOfTheHost::new(VideoCodecNodeIdentity::H264_ENCODER);
    let mut figures = FiguresOfAVideoEncoder::from_zero(WhatANodeShowed::default());
    let _ = answers.take_the_answer_to_the_frame_sent(
        answer(None, vec!["the frame was not encoded".to_owned()]),
        &PortTakingEveryWrite,
        &mut figures,
    );
    assert!(answers.the_next_frame_must_be_a_sync_point());

    let _ = answers.take_the_answer_to_the_frame_sent(
        answer(Some(Ok(VideoFrameEncodeOutcome::NotCheckedOut)), Vec::new()),
        &PortTakingEveryWrite,
        &mut figures,
    );
    assert!(
        answers.the_next_frame_must_be_a_sync_point(),
        "a frame skipped leaves the request"
    );

    let taken = answers.take_the_answer_to_the_frame_sent(
        answer(Some(Ok(VideoFrameEncodeOutcome::Submitted)), Vec::new()),
        &PortTakingEveryWrite,
        &mut figures,
    );
    assert!(taken.is_ok());
    assert!(
        !answers.the_next_frame_must_be_a_sync_point(),
        "the frame on the GPU took the sync point"
    );

    let _ = answers.take_the_answer_to_the_frame_sent(
        answer(
            Some(Ok(VideoFrameEncodeOutcome::Submitted)),
            vec!["an earlier frame was not encoded".to_owned()],
        ),
        &PortTakingEveryWrite,
        &mut figures,
    );
    assert!(
        answers.the_next_frame_must_be_a_sync_point(),
        "a frame not encoded in the same answer asks for the next"
    );
}

/// Fail-without-fix: an encoder that loses pictures, or takes long over them, looks like one that
/// is keeping up.
#[test]
fn each_picture_is_timed_until_it_is_back_and_one_that_never_is_counts_as_lost() {
    let shown = WhatANodeShowed::default();
    let mut answers = EncodeAnswersOfTheHost::new(VideoCodecNodeIdentity::H264_ENCODER);
    let mut figures = FiguresOfAVideoEncoder::from_zero(shown.clone());
    let one_encoded = || VideoFrameEncoded {
        timestamp_ns: 1,
        access_units: vec![EncodedVideoAccessUnit {
            annex_b_access_unit_bytes: vec![0; 100],
            is_sync_point: true,
        }],
        coded_extent: (1280, 720),
        minted_a_session: false,
        nanoseconds_on_the_encoder: Some(2_500_000),
    };
    let mut hand_over = |outcome, frames_encoded, frames_not_encoded, frames_in_flight| {
        figures.received_a_picture(0);
        figures.handed_over_a_picture();
        let _ = answers.take_the_answer_to_the_frame_sent(
            VideoEncodeAnswer {
                the_frame_sent: Some(Ok(outcome)),
                frames_encoded,
                frames_not_encoded,
                frames_in_flight,
            },
            &PortTakingEveryWrite,
            &mut figures,
        );
        figures.show(std::time::Instant::now());
        ["pictures sent", "pictures being encoded", "pictures lost"].map(|name| shown.last(name))
    };

    use VideoFrameEncodeOutcome::{NotCheckedOut, Submitted};
    assert_eq!(hand_over(Submitted, vec![], vec![], 1), [0.0, 1.0, 0.0]);
    assert_eq!(hand_over(Submitted, vec![], vec![], 2), [0.0, 2.0, 0.0]);
    assert_eq!(
        hand_over(Submitted, vec![one_encoded()], vec![], 2),
        [1.0, 2.0, 0.0]
    );
    assert_eq!(
        hand_over(NotCheckedOut, vec![], vec![], 2),
        [1.0, 2.0, 1.0],
        "its producer took it back first"
    );
    assert_eq!(
        hand_over(Submitted, vec![one_encoded()], vec!["failed".to_owned()], 1),
        [2.0, 1.0, 2.0]
    );
    assert_eq!(shown.last("time on the video encoder, ms"), 2.5);
    assert_eq!(
        shown.blocks_ended("encode a picture"),
        [0, 3, 1, 2],
        "the one not taken ends at once, the others the oldest first"
    );
}
