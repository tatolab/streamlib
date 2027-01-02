// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The encoder handed a frame whose write is held back past the bound: the
//! frame is reported stalled and every frame encoded behind it not encoded,
//! none of their slots is taken again while the GPU still holds them, and
//! once the GPU lets them go the next frame opens a new group that decodes.

use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use crate::hardware_test_codec_device::owned_video_encode_device_on_the_first_gpu;
use crate::{
    Codec, EncodeFinished, EncoderUse, FrameType, Preset, SimpleEncoder, SimpleEncoderConfig,
    VideoError,
};

use super::encode_refusals_tests::wait_until_the_gpu_lets_every_frame_go;
use super::encodes_in_flight_tests::{
    PICTURE_HEIGHT, PICTURE_WIDTH, ProducersWriteTimeline, RgbaPictureOnTheDevice,
    decodes_to_pictures, encoder_on, hand_over_the_picture, hand_over_the_view, submit_the_picture,
    timestamp_of_frame,
};
use super::source_leaked_if_let_go_of_early::SourceLeakedIfLetGoOfEarly;
use super::{ENCODES_IN_FLIGHT, EncodeSubmission, FrameNotHandedToTheEncoder};

/// How long a test lets the encoder wait for a held-back encode.
const STALL_BOUND: Duration = Duration::from_millis(300);

/// How much sooner than its bound a timed wait on the GPU may end: Windows
/// counts one in ticks of its own clock.
const EARLIEST_A_TIMED_WAIT_ENDS_BEFORE_ITS_BOUND: Duration = Duration::from_millis(20);

/// The longest a test polls for the GPU to let go of what it held.
const LONGEST_THE_GPU_TAKES_TO_LET_GO: Duration = Duration::from_secs(10);

/// Many times as long as the reaper takes to read every teardown it holds.
pub(super) const LONG_ENOUGH_FOR_THE_REAPER_TO_READ_IT: Duration = Duration::from_millis(500);

/// Poll until `it_let_go`, the reaper having let go of a teardown the GPU
/// finished; a test waits for all of it, so no test process ends with the
/// reaper amid it.
pub(super) fn wait_until_the_reaper_let_go(what: &str, it_let_go: impl Fn() -> bool) {
    let polling_since = Instant::now();
    while !it_let_go() {
        assert!(
            polling_since.elapsed() < LONGEST_THE_GPU_TAKES_TO_LET_GO,
            "{what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Hand the encoder a frame whose write is held back until value 1, then
/// frames encoded behind it until the ring is full.
fn a_stalled_frame_with_frames_behind_it(
    encoder: &mut SimpleEncoder,
    picture: &RgbaPictureOnTheDevice,
    producers_write: &ProducersWriteTimeline,
) -> Vec<EncodeSubmission> {
    let mut submissions = vec![submit_the_picture(
        encoder,
        picture,
        Some(producers_write.the_write_at(1)),
        0,
    )];
    for frame_index in 1..ENCODES_IN_FLIGHT as u64 {
        submissions.push(submit_the_picture(encoder, picture, None, frame_index));
    }
    submissions
}

fn assert_stalled_then_not_encoded(finished: &[EncodeFinished], submissions: &[EncodeSubmission]) {
    let reported: Vec<EncodeSubmission> = finished.iter().map(|f| f.submission).collect();
    assert_eq!(
        reported, submissions,
        "each frame is reported once, in order"
    );
    assert!(
        matches!(
            finished[0].outcome,
            Err(VideoError::EncodeStalled { submission_number: 0, waited }) if waited >= STALL_BOUND
        ),
        "the held-back frame is reported stalled after the bound: {:?}",
        finished[0].outcome
    );
    for behind in &finished[1..] {
        assert!(
            matches!(
                behind.outcome,
                Err(VideoError::EncodedFromAFrameNotEncoded {
                    frame_not_encoded: 0,
                    ..
                })
            ),
            "a frame encoded behind the stalled one is not published: {:?}",
            behind.outcome
        );
    }
}

fn a_stalled_frame_keeps_its_slot_and_the_next_group_opens_on_an_idr(codec: Codec) {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let mut encoder = encoder_on(&codec_device, codec);
    let submissions =
        a_stalled_frame_with_frames_behind_it(&mut encoder, &picture, &producers_write);

    let finished = encoder.wait_for_every_encode_in_flight_at_most(STALL_BOUND);
    assert_stalled_then_not_encoded(&finished, &submissions);
    assert_eq!(
        encoder.frames_in_flight(),
        ENCODES_IN_FLIGHT,
        "{codec:?}: the GPU still holds every frame reported, so each keeps its slot"
    );
    assert_eq!(
        encoder.first_frame_the_gpu_still_holds(),
        Some(submissions[0])
    );

    let refused = hand_over_the_picture(&mut encoder, &picture, None, ENCODES_IN_FLIGHT as u64);
    assert!(
        matches!(
            refused,
            Err(FrameNotHandedToTheEncoder {
                why: VideoError::EncodeSlotStillOnTheGpu {
                    frame_holding_it: 0
                },
                still_read_by_the_gpu: None,
            })
        ),
        "{codec:?}: no frame takes a slot the GPU still holds: {refused:?}"
    );

    producers_write.signal_the_write_at(1);
    let polling_since = Instant::now();
    while encoder.frames_in_flight() > 0 {
        assert!(
            encoder.take_the_finished_encodes().is_empty(),
            "{codec:?}: a frame already reported is not handed out again"
        );
        assert!(
            polling_since.elapsed() < LONGEST_THE_GPU_TAKES_TO_LET_GO,
            "{codec:?}: the GPU lets the stalled frames go once the write lands"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(encoder.first_frame_the_gpu_still_holds(), None);

    let first_after = ENCODES_IN_FLIGHT as u64;
    for frame_index in first_after..first_after + ENCODES_IN_FLIGHT as u64 {
        submit_the_picture(&mut encoder, &picture, None, frame_index);
    }
    let packets: Vec<_> = encoder
        .wait_for_every_encode_in_flight()
        .into_iter()
        .map(|encode_finished| encode_finished.outcome.expect("every later frame encodes"))
        .collect();
    assert_eq!(packets.len(), ENCODES_IN_FLIGHT);
    assert_eq!(
        packets[0].frame_type,
        FrameType::Idr,
        "{codec:?}: the first frame after a stall opens a new group"
    );
    assert!(
        packets[1..]
            .iter()
            .all(|packet| packet.frame_type != FrameType::Idr),
        "{codec:?}: the frames after it predict from it"
    );
    if let Some(pictures) = decodes_to_pictures(codec, &packets) {
        assert_eq!(
            pictures,
            packets.len(),
            "{codec:?}: the group opened after a stall decodes on its own"
        );
    }
}

#[test]
fn h264_a_stalled_frame_keeps_its_slot_and_the_next_group_opens_on_an_idr() {
    a_stalled_frame_keeps_its_slot_and_the_next_group_opens_on_an_idr(Codec::H264);
}

#[test]
fn h265_a_stalled_frame_keeps_its_slot_and_the_next_group_opens_on_an_idr() {
    a_stalled_frame_keeps_its_slot_and_the_next_group_opens_on_an_idr(Codec::H265);
}

#[test]
fn an_encode_held_past_the_bound_is_reported_stalled_instead_of_waited_on() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    let submissions =
        a_stalled_frame_with_frames_behind_it(&mut encoder, &picture, &producers_write);

    let (answered, answer) = mpsc::channel();
    let waiting = std::thread::spawn(move || {
        let finished = encoder.wait_for_every_encode_in_flight_at_most(STALL_BOUND);
        let _ = answered.send(finished);
        encoder
    });
    let finished = answer.recv_timeout(STALL_BOUND * 20);
    // Let the held-back write land, so a wait that never gave up ends and
    // the encoder tears down.
    producers_write.signal_the_write_at(1);
    let _encoder = waiting.join().expect("the waiting thread ends");
    let finished = finished.expect("the wait for a held-back encode gave up at its bound");
    assert_stalled_then_not_encoded(&finished, &submissions);
}

/// A frame reported stalled is handed out and still on the GPU: its source,
/// which its caller let go of, lives until its conversion has read it, and no
/// longer.
#[test]
fn a_frame_reported_stalled_keeps_its_source_until_the_gpu_is_done_with_it() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let the_write = producers_write.the_write_at(1);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    let view = picture.image.view();
    let image = Arc::downgrade(&picture.image);
    let (source_kept, was_let_go_of_early) =
        SourceLeakedIfLetGoOfEarly::new(picture.image, &producers_write, the_write.value);
    let submission = hand_over_the_view(&mut encoder, view, source_kept, Some(the_write), 0)
        .expect("the frame is handed to the encoder");

    let finished = encoder.wait_for_every_encode_in_flight_at_most(STALL_BOUND);
    let let_go_of_as_it_was_reported = was_let_go_of_early.load(Ordering::SeqCst);
    producers_write.signal_the_write_at(1);
    wait_until_the_gpu_lets_every_frame_go(&mut encoder);
    assert_stalled_then_not_encoded(&finished, &[submission]);
    assert!(
        !let_go_of_as_it_was_reported,
        "the source was let go of as its frame was reported stalled"
    );
    assert_eq!(encoder.frames_in_flight(), 0);
    assert!(
        !was_let_go_of_early.load(Ordering::SeqCst),
        "the source was let go of before its conversion"
    );
    assert_eq!(
        image.strong_count(),
        0,
        "the image is destroyed once the GPU is done with the stalled frame"
    );
}

#[test]
fn a_synchronous_drain_keeps_every_packet_read_back_beside_a_frame_not_encoded() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    let encoded = submit_the_picture(&mut encoder, &picture, None, 0);
    let _ = encoder.wait_for_every_encode_in_flight();
    let read_back = submit_the_picture(&mut encoder, &picture, None, 1);
    let stalled = submit_the_picture(
        &mut encoder,
        &picture,
        Some(producers_write.the_write_at(1)),
        2,
    );
    assert!(encoded.number < read_back.number);

    let drained = encoder.every_packet_once_every_encode_in_flight_finished();
    producers_write.signal_the_write_at(1);
    assert!(
        matches!(drained, Err(VideoError::EncodeStalled { submission_number, .. }) if submission_number == stalled.number),
        "the drain answers why the stalled frame has no packet: {drained:?}"
    );
    let kept = encoder.take_the_finished_encodes();
    assert_eq!(
        kept.iter().map(|f| f.submission).collect::<Vec<_>>(),
        vec![read_back],
        "the packet read back beside the stalled frame is kept, not dropped"
    );
    assert!(kept[0].outcome.is_ok());
}

/// An encoder torn down while the GPU holds a frame waiting for a write
/// that has not landed returns at its teardown bound and leaves what the GPU
/// may still use alive, the picture its caller let go of included. Once the
/// write lands and the GPU is done, all of it is destroyed.
#[test]
fn an_encoder_torn_down_while_the_gpu_holds_a_frame_returns_at_its_bound() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let holders_of_the_device = Arc::strong_count(&codec_device);
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    let the_write = producers_write.the_write_at(1);
    let view = picture.image.view();
    let image = Arc::downgrade(&picture.image);
    let (source_kept, was_let_go_of_early) =
        SourceLeakedIfLetGoOfEarly::new(picture.image, &producers_write, the_write.value);
    hand_over_the_view(&mut encoder, view, source_kept, Some(the_write), 0)
        .expect("the frame is handed to the encoder");

    let (torn_down, teardown) = mpsc::channel();
    let tearing_down = std::thread::spawn(move || {
        let started = Instant::now();
        drop(encoder);
        let _ = torn_down.send(started.elapsed());
    });
    let took = teardown.recv_timeout(super::LONGEST_A_TEARDOWN_WAITS * 3);
    std::thread::sleep(LONG_ENOUGH_FOR_THE_REAPER_TO_READ_IT);
    let pictures_alive_while_held_back = image.strong_count();
    let let_go_of_while_held_back = was_let_go_of_early.load(Ordering::SeqCst);
    // Let the held-back write land, so a teardown that never gave up ends.
    producers_write.signal_the_write_at(1);
    tearing_down.join().expect("the teardown thread ends");
    let took = took.expect("the teardown gave up at its bound");
    assert!(
        took + EARLIEST_A_TIMED_WAIT_ENDS_BEFORE_ITS_BOUND >= super::LONGEST_A_TEARDOWN_WAITS,
        "the teardown waited its bound for the GPU first: {took:?}"
    );
    assert!(
        !let_go_of_while_held_back,
        "the teardown let go of the picture the GPU had yet to read"
    );
    assert_eq!(
        pictures_alive_while_held_back, 1,
        "the picture is left alive while the GPU has yet to read it"
    );
    wait_until_the_reaper_let_go("the picture is destroyed once the GPU is done", || {
        image.strong_count() == 0
    });
    assert!(!was_let_go_of_early.load(Ordering::SeqCst));
    drop(producers_write);
    wait_until_the_reaper_let_go("nothing of the encoder still holds its device", || {
        Arc::strong_count(&codec_device) == holders_of_the_device
    });
}

/// A raw upload refused while the GPU still holds a stalled frame does not
/// take the IDR the stall owes: the first upload taken after it opens a
/// new group.
#[test]
fn a_raw_upload_refused_behind_a_stall_leaves_the_owed_idr_to_the_next_upload_taken() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let mut encoder = encoder_on(&codec_device, Codec::H264);
    submit_the_picture(&mut encoder, &picture, None, 0);
    let _ = encoder.wait_for_every_encode_in_flight();
    submit_the_picture(
        &mut encoder,
        &picture,
        Some(producers_write.the_write_at(1)),
        1,
    );
    let finished = encoder.wait_for_every_encode_in_flight_at_most(STALL_BOUND);
    assert!(matches!(
        finished[0].outcome,
        Err(VideoError::EncodeStalled { .. })
    ));

    let nv12_picture = vec![128u8; (PICTURE_WIDTH * PICTURE_HEIGHT * 3 / 2) as usize];
    for _ in 0..2 {
        let refused = encoder.submit_frame(&nv12_picture, Some(timestamp_of_frame(2)));
        assert!(
            matches!(refused, Err(VideoError::EncodeSlotStillOnTheGpu { .. })),
            "the upload is refused while the GPU still holds the stalled frame: {refused:?}"
        );
    }
    producers_write.signal_the_write_at(1);
    let polling_since = Instant::now();
    while encoder.frames_in_flight() > 0 {
        let _ = encoder.take_the_finished_encodes();
        assert!(polling_since.elapsed() < LONGEST_THE_GPU_TAKES_TO_LET_GO);
        std::thread::sleep(Duration::from_millis(5));
    }

    let packets = encoder
        .submit_frame(&nv12_picture, Some(timestamp_of_frame(3)))
        .expect("the upload is taken once the GPU let the stalled frame go");
    assert_eq!(
        packets.last().map(|packet| packet.frame_type),
        Some(FrameType::Idr),
        "the first upload taken after the stall opens a new group"
    );
}

/// Fail-without-fix: counted in frames of the 60 a second the encoder was told, no IDR comes
/// before frame 120, two minutes into a stream of one frame a second.
#[test]
fn a_live_stream_slower_than_its_encoder_was_told_opens_a_group_each_interval() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let mut encoder = SimpleEncoder::new(
        codec_device,
        SimpleEncoderConfig {
            width: PICTURE_WIDTH,
            height: PICTURE_HEIGHT,
            fps: 60,
            codec: Codec::H264,
            encoder_use: EncoderUse::LiveStream,
            idr_interval_secs: 2,
            ..SimpleEncoderConfig::default()
        },
    )
    .expect("an encode session on the owned device");
    let nv12_picture = vec![128u8; (PICTURE_WIDTH * PICTURE_HEIGHT * 3 / 2) as usize];
    let which_are_idrs: Vec<bool> = (0..5)
        .flat_map(|second| {
            encoder
                .submit_frame(&nv12_picture, Some(second * 1_000_000_000))
                .expect("the frame is encoded")
        })
        .map(|packet| packet.frame_type == FrameType::Idr)
        .collect();
    assert_eq!(which_are_idrs, [true, false, true, false, true]);
}

/// With no header before every IDR, the first IDR stalling leaves the
/// header to the IDR that opens the group after it: the first packet handed
/// out starts a stream a decoder can open.
#[test]
fn the_first_idr_handed_out_after_the_first_one_stalled_carries_the_header() {
    let Some(codec_device) = owned_video_encode_device_on_the_first_gpu() else {
        return;
    };
    let picture = RgbaPictureOnTheDevice::cleared_to(&codec_device, [0.8, 0.2, 0.1, 1.0]);
    let producers_write = ProducersWriteTimeline::at_zero(&codec_device);
    let mut encoder = SimpleEncoder::new(
        Arc::clone(&codec_device),
        SimpleEncoderConfig {
            width: PICTURE_WIDTH,
            height: PICTURE_HEIGHT,
            fps: 30,
            codec: Codec::H264,
            preset: Preset::BenchmarkCqp18,
            encoder_use: EncoderUse::LiveStream,
            idr_interval_secs: 1,
            prepend_header_to_idr: Some(false),
            ..SimpleEncoderConfig::default()
        },
    )
    .expect("an encode session on the owned device");
    submit_the_picture(
        &mut encoder,
        &picture,
        Some(producers_write.the_write_at(1)),
        0,
    );
    let finished = encoder.wait_for_every_encode_in_flight_at_most(STALL_BOUND);
    assert!(matches!(
        finished[0].outcome,
        Err(VideoError::EncodeStalled { .. })
    ));
    producers_write.signal_the_write_at(1);
    let polling_since = Instant::now();
    while encoder.frames_in_flight() > 0 {
        let _ = encoder.take_the_finished_encodes();
        assert!(polling_since.elapsed() < LONGEST_THE_GPU_TAKES_TO_LET_GO);
        std::thread::sleep(Duration::from_millis(5));
    }

    submit_the_picture(&mut encoder, &picture, None, 1);
    let recovered = encoder.wait_for_every_encode_in_flight();
    let packet = match &recovered[..] {
        [
            EncodeFinished {
                outcome: Ok(packet),
                ..
            },
        ] => packet,
        other => panic!("the frame after the stall is encoded: {other:?}"),
    };
    assert_eq!(packet.frame_type, FrameType::Idr);
    assert!(
        packet.data.starts_with(encoder.header()),
        "the first IDR handed out carries the header"
    );
    submit_the_picture(&mut encoder, &picture, None, 2);
    encoder.force_idr();
    submit_the_picture(&mut encoder, &picture, None, 3);
    for finished in encoder.wait_for_every_encode_in_flight() {
        let packet = finished.outcome.expect("encoded");
        assert!(
            !packet.data.starts_with(encoder.header()),
            "only the first IDR handed out carries it"
        );
    }
}
