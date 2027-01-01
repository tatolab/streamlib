// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_consumer_rhi::VulkanLayout;
use streamlib_surface_client::SurfaceShareConnection;
use streamlib_vulkan_video::{
    EncodeFinished, EncodePacket, EncodeSubmission, FrameType, VideoError,
};

use crate::video_frames_on_the_gpu::{
    SurfaceHeldUntilTheGpuLetsGo, VideoFrameOnTheGpu, VideoFramesOnTheGpu,
};

/// A layout the encode leaves a texture in that differs from the one it was
/// published in, so letting the frame go publishes it.
const LAYOUT_LEFT_IN: VulkanLayout = VulkanLayout(5);

fn handed(number: u64, timestamp_ns: i64, minted_a_session: bool) -> VideoFrameOnTheGpu {
    VideoFrameOnTheGpu {
        submission: EncodeSubmission { number },
        surface_held: None,
        timestamp_ns,
        coded_extent: (1920, 1088),
        minted_a_session,
    }
}

/// A frame holding surface `surface-<number>` until the GPU lets it go.
fn handed_holding_its_surface(number: u64, timestamp_ns: i64) -> VideoFrameOnTheGpu {
    VideoFrameOnTheGpu {
        surface_held: Some(SurfaceHeldUntilTheGpuLetsGo {
            surface_id: format!("surface-{number}"),
            layout_to_publish: Some(LAYOUT_LEFT_IN),
        }),
        ..handed(number, timestamp_ns, false)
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
            time_on_the_encoder: Some(std::time::Duration::from_micros(number)),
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

fn encoded_from(number: u64, frame_not_encoded: u64) -> EncodeFinished {
    EncodeFinished {
        submission: EncodeSubmission { number },
        outcome: Err(VideoError::EncodedFromAFrameNotEncoded {
            submission_number: number,
            frame_not_encoded,
        }),
    }
}

/// A surface-share connection whose service is gone: each layout a frame
/// let go of publishes is refused, which reports which surface it was.
fn surface_share_with_no_service() -> SurfaceShareConnection {
    let (surface_share, service) = SurfaceShareConnection::pair().unwrap();
    drop(service);
    surface_share
}

fn layouts_published_for(not_encoded: &[String]) -> Vec<String> {
    not_encoded
        .iter()
        .filter(|why| why.contains("could not be published"))
        .map(|why| {
            why.split('"')
                .nth(1)
                .expect("the surface named in quotes")
                .to_string()
        })
        .collect()
}

/// Each frame read back carries its own frame's timestamp, in the order the
/// frames were handed, however many are read back in one answer.
#[test]
fn every_frame_read_back_keeps_its_own_timestamp_and_order() {
    let (surface_share, _peer) = SurfaceShareConnection::pair().unwrap();
    let mut on_the_gpu = VideoFramesOnTheGpu::default();
    for (number, timestamp_ns) in [(0, 100), (1, 133), (2, 166)] {
        on_the_gpu.handed(handed(number, timestamp_ns, number == 0));
    }
    on_the_gpu.finished(
        "H264Encoder",
        &surface_share,
        vec![encoded(0), encoded(1)],
        Some(EncodeSubmission { number: 2 }),
    );
    assert_eq!(on_the_gpu.frames_the_gpu_holds(), 1);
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
    on_the_gpu.finished("H264Encoder", &surface_share, vec![encoded(2)], None);
    assert_eq!(on_the_gpu.take_what_was_read_back().0[0].timestamp_ns, 166);
    assert_eq!(on_the_gpu.frames_the_gpu_holds(), 0);
}

/// A stalled frame and every frame behind it are reported, none of them
/// published; each keeps its surface checked out and its layout unpublished
/// until the GPU lets it go; and the session the stalled frame opened is
/// opened by the next frame encoded.
#[test]
fn a_stalled_frame_and_those_behind_it_are_held_until_the_gpu_lets_them_go() {
    let surface_share = surface_share_with_no_service();
    let mut on_the_gpu = VideoFramesOnTheGpu::default();
    on_the_gpu.handed(VideoFrameOnTheGpu {
        minted_a_session: true,
        ..handed_holding_its_surface(0, 100)
    });
    on_the_gpu.handed(handed_holding_its_surface(1, 133));
    on_the_gpu.finished(
        "H264Encoder",
        &surface_share,
        vec![stalled(0), encoded_from(1, 0)],
        Some(EncodeSubmission { number: 0 }),
    );
    let (frames_encoded, not_encoded) = on_the_gpu.take_what_was_read_back();
    assert!(
        frames_encoded.is_empty(),
        "no frame is published between a stall and the next group: {frames_encoded:?}"
    );
    assert_eq!(not_encoded.len(), 2, "{not_encoded:?}");
    assert!(
        not_encoded[0].contains("stamped 100") && not_encoded[0].contains("did not finish"),
        "{not_encoded:?}"
    );
    assert!(not_encoded[1].contains("stamped 133"), "{not_encoded:?}");
    assert_eq!(on_the_gpu.still_held_after_they_were_reported(), 2);

    on_the_gpu.finished(
        "H264Encoder",
        &surface_share,
        Vec::new(),
        Some(EncodeSubmission { number: 1 }),
    );
    assert_eq!(
        layouts_published_for(&on_the_gpu.take_what_was_read_back().1),
        ["surface-0"],
        "only the frame the GPU let go of is let go of"
    );

    on_the_gpu.handed(handed(2, 166, false));
    on_the_gpu.finished("H264Encoder", &surface_share, vec![encoded(2)], None);
    let (frames_encoded, not_encoded) = on_the_gpu.take_what_was_read_back();
    assert_eq!(layouts_published_for(&not_encoded), ["surface-1"]);
    assert_eq!(on_the_gpu.still_held_after_they_were_reported(), 0);
    assert_eq!(
        frames_encoded
            .iter()
            .map(|frame| (frame.timestamp_ns, frame.minted_a_session))
            .collect::<Vec<_>>(),
        [(166, true)]
    );
}

/// A frame refused after the GPU began to read it is reported and held
/// until the GPU lets it go.
#[test]
fn a_frame_refused_while_the_gpu_reads_it_is_held_until_the_gpu_lets_it_go() {
    let surface_share = surface_share_with_no_service();
    let mut on_the_gpu = VideoFramesOnTheGpu::default();
    on_the_gpu.refused_while_the_gpu_reads_it(
        "H264Encoder",
        handed_holding_its_surface(0, 100),
        "the encode queue refused it",
    );
    assert_eq!(
        on_the_gpu.frames_the_gpu_holds(),
        on_the_gpu.still_held_after_they_were_reported(),
        "it waits for no read back"
    );
    on_the_gpu.let_go_of_the_frames_the_gpu_is_done_with(
        "H264Encoder",
        &surface_share,
        Some(EncodeSubmission { number: 0 }),
    );
    let (_, not_encoded) = on_the_gpu.take_what_was_read_back();
    assert!(not_encoded[0].contains("stamped 100"), "{not_encoded:?}");
    assert!(layouts_published_for(&not_encoded).is_empty());
    on_the_gpu.let_go_of_the_frames_the_gpu_is_done_with("H264Encoder", &surface_share, None);
    assert_eq!(
        layouts_published_for(&on_the_gpu.take_what_was_read_back().1),
        ["surface-0"]
    );
}

/// A packet read back for a frame no frame on the GPU names is reported and
/// dropped, never published under another frame's timestamp or extent.
#[test]
fn a_frame_read_back_out_of_order_is_reported() {
    let (surface_share, _peer) = SurfaceShareConnection::pair().unwrap();
    let mut on_the_gpu = VideoFramesOnTheGpu::default();
    on_the_gpu.handed(handed(3, 100, false));
    on_the_gpu.finished(
        "H264Encoder",
        &surface_share,
        vec![encoded(1), encoded(2)],
        Some(EncodeSubmission { number: 3 }),
    );
    let (frames_encoded, not_encoded) = on_the_gpu.take_what_was_read_back();
    assert!(frames_encoded.is_empty(), "{frames_encoded:?}");
    assert_eq!(not_encoded.len(), 2, "{not_encoded:?}");
    assert!(
        not_encoded
            .iter()
            .all(|why| why.contains("which no frame on the GPU names")),
        "{not_encoded:?}"
    );
    assert_eq!(
        on_the_gpu.frames_the_gpu_holds(),
        1,
        "the frame still on the GPU is kept"
    );
}

/// A frame the encoder skipped is reported as never read back, and the
/// frame read back after it keeps its own timestamp.
#[test]
fn a_frame_read_back_past_one_skipped_keeps_its_own_timestamp() {
    let (surface_share, _peer) = SurfaceShareConnection::pair().unwrap();
    let mut on_the_gpu = VideoFramesOnTheGpu::default();
    on_the_gpu.handed(handed(0, 100, false));
    on_the_gpu.handed(handed(1, 133, false));
    on_the_gpu.finished("H264Encoder", &surface_share, vec![encoded(1)], None);
    let (frames_encoded, not_encoded) = on_the_gpu.take_what_was_read_back();
    assert_eq!(not_encoded.len(), 1, "{not_encoded:?}");
    assert!(
        not_encoded[0].contains("stamped 100") && not_encoded[0].contains("never read it back"),
        "{not_encoded:?}"
    );
    assert_eq!(
        frames_encoded
            .iter()
            .map(|frame| frame.timestamp_ns)
            .collect::<Vec<_>>(),
        [133]
    );
}

/// A frame reported not encoded still counts as on the GPU while the GPU
/// holds it, so a node that idles keeps collecting until it is let go of.
#[test]
fn a_frame_reported_and_still_held_counts_until_the_gpu_lets_it_go() {
    let surface_share = surface_share_with_no_service();
    let mut on_the_gpu = VideoFramesOnTheGpu::default();
    on_the_gpu.handed(handed_holding_its_surface(0, 100));
    on_the_gpu.finished(
        "H264Encoder",
        &surface_share,
        vec![stalled(0)],
        Some(EncodeSubmission { number: 0 }),
    );
    assert_eq!(
        on_the_gpu.frames_the_gpu_holds(),
        on_the_gpu.still_held_after_they_were_reported(),
        "nothing is left to read back"
    );
    assert_eq!(
        on_the_gpu.frames_the_gpu_holds(),
        1,
        "the stalled frame is still held"
    );
    on_the_gpu.finished("H264Encoder", &surface_share, Vec::new(), None);
    assert_eq!(on_the_gpu.frames_the_gpu_holds(), 0);
    assert_eq!(
        layouts_published_for(&on_the_gpu.take_what_was_read_back().1),
        ["surface-0"]
    );
}

fn copy_stalled() -> VideoError {
    VideoError::PixelBufferCopyStalled {
        waited: std::time::Duration::from_secs(2),
    }
}

#[test]
fn a_pixel_buffer_a_stalled_copy_reads_stays_checked_out_until_the_copy_lands() {
    let surface_share = surface_share_with_no_service();
    let mut frames = VideoFramesOnTheGpu::default();
    let why = frames.a_pixel_buffer_not_handed("Encoder", "surface-7", &copy_stalled(), true);
    assert!(why.starts_with("Encoder: encode failed: "), "{why}");
    assert!(
        !frames.let_go_of_the_check_out_unless_the_gpu_reads_it(
            "Encoder",
            &surface_share,
            "surface-7",
            false
        ),
        "the hand-off keeps the check-out a stalled copy reads"
    );
    assert_eq!(
        frames.frames_the_gpu_holds(),
        1,
        "an idle node keeps collecting"
    );
    assert_eq!(
        frames.still_held_after_they_were_reported(),
        1,
        "imports and the session wait for the copy"
    );

    let let_go_of = frames.let_go_of_the_pixel_buffers_once_their_copies_landed(
        "Encoder",
        &surface_share,
        true,
    );
    assert!(let_go_of.is_empty(), "held while the copy is on the GPU");
    assert!(frames.a_copy_still_reads("surface-7"));

    let let_go_of = frames.let_go_of_the_pixel_buffers_once_their_copies_landed(
        "Encoder",
        &surface_share,
        false,
    );
    assert_eq!(let_go_of, ["surface-7"]);
    assert!(!frames.a_copy_still_reads("surface-7"));
    assert_eq!(frames.frames_the_gpu_holds(), 0);
    assert_eq!(frames.still_held_after_they_were_reported(), 0);
}

/// A copy stalls and lands, and the next frame's copy stalls before any
/// collection: both surfaces are let go of once the last copy lands.
#[test]
fn two_copies_stalling_in_turn_each_keep_their_surface_until_the_last_lands() {
    let surface_share = surface_share_with_no_service();
    let mut frames = VideoFramesOnTheGpu::default();
    frames.a_pixel_buffer_not_handed("Encoder", "surface-a", &copy_stalled(), true);
    frames.a_pixel_buffer_not_handed("Encoder", "surface-b", &copy_stalled(), true);
    assert_eq!(frames.still_held_after_they_were_reported(), 2);
    let let_go_of = frames.let_go_of_the_pixel_buffers_once_their_copies_landed(
        "Encoder",
        &surface_share,
        false,
    );
    assert_eq!(
        let_go_of,
        ["surface-a", "surface-b"],
        "neither check-out is lost"
    );
    assert_eq!(frames.frames_the_gpu_holds(), 0);
}

/// A refusal of any kind while a copy is on the GPU, as a wait for the copy
/// the device refused, keeps the surface it may read.
#[test]
fn a_pixel_buffer_refused_while_a_copy_is_on_the_gpu_stays_checked_out_whatever_the_refusal() {
    let surface_share = surface_share_with_no_service();
    let mut frames = VideoFramesOnTheGpu::default();
    frames.a_pixel_buffer_not_handed(
        "Encoder",
        "surface-7",
        &VideoError::Rhi("the wait for the copy was refused: device lost".to_owned()),
        true,
    );
    assert!(!frames.let_go_of_the_check_out_unless_the_gpu_reads_it(
        "Encoder",
        &surface_share,
        "surface-7",
        false
    ));
    assert_eq!(frames.still_held_after_they_were_reported(), 1);
}

#[test]
fn a_pixel_buffer_refused_with_no_copy_on_the_gpu_is_let_go_of_at_once() {
    let surface_share = surface_share_with_no_service();
    let mut frames = VideoFramesOnTheGpu::default();
    frames.a_pixel_buffer_not_handed(
        "Encoder",
        "surface-7",
        &VideoError::Configuration("rows too short".to_owned()),
        false,
    );
    assert!(frames.let_go_of_the_check_out_unless_the_gpu_reads_it(
        "Encoder",
        &surface_share,
        "surface-7",
        false
    ));
    assert!(
        !frames.let_go_of_the_check_out_unless_the_gpu_reads_it(
            "Encoder",
            &surface_share,
            "surface-8",
            true
        ),
        "a frame the GPU reads in place keeps its check-out"
    );
    assert_eq!(frames.frames_the_gpu_holds(), 0);
}
