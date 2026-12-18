// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::unix::net::UnixStream;

use streamlib_vulkan_video::{
    EncodeFinished, EncodePacket, EncodeSubmission, FrameType, VideoError,
};

use crate::video_frames_on_the_gpu::{VideoFrameOnTheGpu, VideoFramesOnTheGpu};

fn handed(number: u64, timestamp_ns: i64, minted_a_session: bool) -> VideoFrameOnTheGpu {
    VideoFrameOnTheGpu {
        submission: EncodeSubmission { number },
        surface_id_checked_out: None,
        layout_to_publish: None,
        timestamp_ns,
        coded_extent: (1920, 1088),
        minted_a_session,
    }
}

fn encoded(number: u64) -> EncodeFinished {
    EncodeFinished {
        submission: EncodeSubmission { number },
        outcome: Ok(EncodePacket {
            data: vec![0, 0, 0, 1, number as u8],
            frame_type: FrameType::P,
            pts: number,
            is_keyframe: number == 0,
            timestamp_ns: None,
        }),
    }
}

fn stalled(number: u64) -> EncodeFinished {
    EncodeFinished {
        submission: EncodeSubmission { number },
        outcome: Err(VideoError::EncodeStalled {
            submission_number: number,
            waited: std::time::Duration::from_secs(2),
        }),
    }
}

/// Each frame read back carries its own frame's timestamp, in the order the
/// frames were handed, however many are read back in one answer.
#[test]
fn every_frame_read_back_keeps_its_own_timestamp_and_order() {
    let (surface_share, _peer) = UnixStream::pair().unwrap();
    let mut on_the_gpu = VideoFramesOnTheGpu::default();
    for (number, timestamp_ns) in [(0, 100), (1, 133), (2, 166)] {
        on_the_gpu.handed(handed(number, timestamp_ns, number == 0));
    }
    on_the_gpu.finished("H264Encoder", &surface_share, vec![encoded(0), encoded(1)]);
    assert_eq!(on_the_gpu.count(), 1);
    let (frames_encoded, not_encoded) = on_the_gpu.take_what_was_read_back();
    assert!(not_encoded.is_empty(), "{not_encoded:?}");
    assert_eq!(
        frames_encoded
            .iter()
            .map(|frame| (
                frame.timestamp_ns,
                frame.minted_a_session,
                frame.access_units[0].annex_b_access_unit_bytes[4]
            ))
            .collect::<Vec<_>>(),
        [(100, true, 0), (133, false, 1)]
    );
    on_the_gpu.finished("H264Encoder", &surface_share, vec![encoded(2)]);
    assert_eq!(on_the_gpu.take_what_was_read_back().0[0].timestamp_ns, 166);
    assert_eq!(on_the_gpu.count(), 0);
}

/// A minted session's first frame that stalled is reported by its
/// timestamp, and the next frame encoded is the one that opens the session.
#[test]
fn a_stalled_frame_is_reported_and_the_session_it_opened_is_opened_by_the_next() {
    let (surface_share, _peer) = UnixStream::pair().unwrap();
    let mut on_the_gpu = VideoFramesOnTheGpu::default();
    on_the_gpu.handed(handed(0, 100, true));
    on_the_gpu.handed(handed(1, 133, false));
    on_the_gpu.finished("H264Encoder", &surface_share, vec![stalled(0), encoded(1)]);
    let (frames_encoded, not_encoded) = on_the_gpu.take_what_was_read_back();
    assert_eq!(not_encoded.len(), 1);
    assert!(
        not_encoded[0].contains("stamped 100") && not_encoded[0].contains("did not finish"),
        "{not_encoded:?}"
    );
    assert_eq!(frames_encoded.len(), 1);
    assert_eq!(
        (
            frames_encoded[0].timestamp_ns,
            frames_encoded[0].minted_a_session
        ),
        (133, true)
    );
}

/// A frame read back out of the order handed is reported, not taken for the
/// frame it is not.
#[test]
fn a_frame_read_back_out_of_order_is_reported() {
    let (surface_share, _peer) = UnixStream::pair().unwrap();
    let mut on_the_gpu = VideoFramesOnTheGpu::default();
    on_the_gpu.handed(handed(0, 100, false));
    on_the_gpu.finished("H264Encoder", &surface_share, vec![encoded(1), encoded(2)]);
    let (_, not_encoded) = on_the_gpu.take_what_was_read_back();
    assert_eq!(not_encoded.len(), 2, "{not_encoded:?}");
    assert!(
        not_encoded[0].contains("where frame 0 was the oldest"),
        "{not_encoded:?}"
    );
    assert!(
        not_encoded[1].contains("no frame on the GPU names"),
        "{not_encoded:?}"
    );
}
