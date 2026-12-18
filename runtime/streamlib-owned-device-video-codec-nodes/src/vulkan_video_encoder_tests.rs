// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::VideoCodecNodeIdentity;
use crate::encoded_video_publication::EncodedVideoOutputPort;
use crate::video_encode_on_a_device::{VideoEncodeAnswer, VideoFrameEncodeOutcome};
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
    let _ = answers.take_the_answer_to_the_frame_sent(
        answer(None, vec!["the frame was not encoded".to_owned()]),
        &PortTakingEveryWrite,
    );
    assert!(answers.the_next_frame_must_be_a_sync_point());

    let _ = answers.take_the_answer_to_the_frame_sent(
        answer(Some(Ok(VideoFrameEncodeOutcome::NotCheckedOut)), Vec::new()),
        &PortTakingEveryWrite,
    );
    assert!(
        answers.the_next_frame_must_be_a_sync_point(),
        "a frame skipped leaves the request"
    );

    let taken = answers.take_the_answer_to_the_frame_sent(
        answer(Some(Ok(VideoFrameEncodeOutcome::Submitted)), Vec::new()),
        &PortTakingEveryWrite,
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
    );
    assert!(
        answers.the_next_frame_must_be_a_sync_point(),
        "a frame not encoded in the same answer asks for the next"
    );
}
