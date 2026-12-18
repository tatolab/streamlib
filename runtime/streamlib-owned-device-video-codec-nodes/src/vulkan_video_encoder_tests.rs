// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::video_encode_on_a_device::VideoFrameEncodeOutcome;
use crate::vulkan_video_encoder::a_sync_point_is_still_asked_for;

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
