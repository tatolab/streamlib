// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use objc2::ClassType;

use super::*;

fn a_format(
    width: u32,
    height: u32,
    core_video_pixel_format: u32,
    highest_frames_per_second: f64,
) -> AvFoundationFormatCandidate {
    AvFoundationFormatCandidate {
        width,
        height,
        core_video_pixel_format,
        highest_frames_per_second,
        shortest_frame_duration: None,
    }
}

const BGRA: u32 = u32::from_be_bytes(*b"BGRA");
const YUYV: u32 = u32::from_be_bytes(*b"yuvs");

#[test]
fn the_largest_format_within_the_cap_is_chosen() {
    let formats = [
        a_format(640, 480, CORE_VIDEO_NV12_VIDEO_RANGE, 30.0),
        a_format(1920, 1080, CORE_VIDEO_NV12_VIDEO_RANGE, 30.0),
        a_format(3840, 2160, CORE_VIDEO_NV12_VIDEO_RANGE, 30.0),
        a_format(1280, 720, CORE_VIDEO_NV12_VIDEO_RANGE, 60.0),
    ];
    assert_eq!(
        index_of_the_format_to_capture_in(&formats, 1920, 1080),
        Some(1)
    );
}

#[test]
fn at_one_extent_the_faster_format_wins_and_then_video_range_biplanar() {
    let formats = [
        a_format(1280, 720, BGRA, 30.0),
        a_format(1280, 720, CORE_VIDEO_NV12_FULL_RANGE, 30.0),
        a_format(1280, 720, CORE_VIDEO_NV12_VIDEO_RANGE, 30.0),
        a_format(1280, 720, YUYV, 60.0),
    ];
    assert_eq!(
        index_of_the_format_to_capture_in(&formats, 1920, 1080),
        Some(3)
    );
    assert_eq!(
        index_of_the_format_to_capture_in(&formats[..3], 1920, 1080),
        Some(2)
    );
}

#[test]
fn a_device_with_nothing_within_the_cap_captures_in_its_smallest_format() {
    let formats = [
        a_format(3840, 2160, CORE_VIDEO_NV12_VIDEO_RANGE, 30.0),
        a_format(1920, 1080, CORE_VIDEO_NV12_VIDEO_RANGE, 30.0),
    ];
    assert_eq!(
        index_of_the_format_to_capture_in(&formats, 640, 480),
        Some(1)
    );
}

#[test]
fn biplanar_formats_are_delivered_as_they_are_and_anything_else_as_video_range() {
    assert_eq!(
        core_video_pixel_format_to_deliver_for(CORE_VIDEO_NV12_FULL_RANGE),
        CORE_VIDEO_NV12_FULL_RANGE
    );
    assert_eq!(
        core_video_pixel_format_to_deliver_for(BGRA),
        CORE_VIDEO_NV12_VIDEO_RANGE
    );
}

#[test]
fn a_host_time_reads_back_in_nanoseconds() {
    let host_time = CMTime {
        value: 1_500_000,
        timescale: 1_000_000,
        flags: CMTimeFlags::Valid,
        epoch: 0,
    };
    assert_eq!(nanoseconds_of_a_host_time(host_time), Some(1_500_000_000));
    let invalid = CMTime {
        flags: CMTimeFlags::empty(),
        ..host_time
    };
    assert_eq!(nanoseconds_of_a_host_time(invalid), None);
}

#[test]
fn listing_cameras_succeeds_with_or_without_one_attached() {
    let devices = list_avfoundation_capture_devices();
    let unique: std::collections::HashSet<&str> =
        devices.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(unique.len(), devices.len());
}

/// The time from one frame to the next at 30 frames per second.
const FRAME_INTERVAL_NS: i64 = 33_333_333;

/// How long after its capture a frame reaches the delegate when nothing holds it up.
const DELIVERY_DELAY_NS: i64 = 2_000_000;

/// The frames delivered before a test's own, enough to tell the camera's frame interval.
const STEADY_FRAMES: i64 = 10;

/// The place after `STEADY_FRAMES` frames, each on time, the next expected at `STEADY_FRAMES`.
fn place_after_steady_frames() -> PlaceInTheCamerasSequence {
    let mut place = PlaceInTheCamerasSequence::default();
    for frame in 0..STEADY_FRAMES {
        assert_eq!(deliver_on_time(&mut place, frame), frame as u64);
    }
    place
}

fn deliver_on_time(place: &mut PlaceInTheCamerasSequence, frame: i64) -> u64 {
    deliver_with_its_time_slipped(place, frame, 0)
}

/// Deliver `frame` on time, its presentation time `slip_ns` ahead of its capture.
fn deliver_with_its_time_slipped(
    place: &mut PlaceInTheCamerasSequence,
    frame: i64,
    slip_ns: i64,
) -> u64 {
    let captured_ns = frame * FRAME_INTERVAL_NS;
    place.of_a_delivered_frame(Some(captured_ns + slip_ns), captured_ns + DELIVERY_DELAY_NS)
}

/// Deliver `frame`, captured on time, at `arrival_ns`.
fn deliver_at(place: &mut PlaceInTheCamerasSequence, frame: i64, arrival_ns: i64) -> u64 {
    place.of_a_delivered_frame(Some(frame * FRAME_INTERVAL_NS), arrival_ns)
}

/// A jitter of up to `most_ns` either way, the same for `frame` on every run.
fn jitter_ns(frame: i64, most_ns: i64) -> i64 {
    frame * 7_919 % 1_009 * most_ns / 504 - most_ns
}

/// Fail-without-fix: a frame dropped without a call to the delegate skips no tick, and the beat
/// drifts from the camera.
#[test]
fn frames_the_session_dropped_without_a_word_take_their_places_in_the_cameras_sequence() {
    let mut place = place_after_steady_frames();
    // The delegate returns from frame 10 late, so frame 11, kept for it, arrives late and 12 and
    // 13 are dropped.
    let arrival_of_the_late_frame_ns = 10 * FRAME_INTERVAL_NS + 125_000_000;
    let places = [
        deliver_on_time(&mut place, 10),
        deliver_at(&mut place, 11, arrival_of_the_late_frame_ns),
        deliver_on_time(&mut place, 14),
        deliver_on_time(&mut place, 15),
    ];
    assert_eq!(places, [10, 11, 14, 15]);
}

#[test]
fn frames_delivered_late_pass_over_none() {
    let mut place = place_after_steady_frames();
    let arrival_ns = 13 * FRAME_INTERVAL_NS;
    let places = [10, 11, 12].map(|frame| {
        deliver_at(&mut place, frame, arrival_ns + frame * 1_000_000)
    });
    assert_eq!(places, [10, 11, 12]);
    assert_eq!(deliver_on_time(&mut place, 13), 13);
}

#[test]
fn a_slip_of_a_presentation_time_moves_no_frame_in_the_cameras_sequence() {
    for slip_ns in [6 * FRAME_INTERVAL_NS, -6 * FRAME_INTERVAL_NS] {
        let mut place = place_after_steady_frames();
        let slipped = [10, 11, 12]
            .map(|frame| deliver_with_its_time_slipped(&mut place, frame, slip_ns));
        let slipped_back = [13, 14].map(|frame| deliver_on_time(&mut place, frame));
        assert_eq!((slipped, slipped_back), ([10, 11, 12], [13, 14]), "{slip_ns} ns");
    }
}

#[test]
fn a_drop_the_session_tells_of_is_counted_once() {
    let mut place = place_after_steady_frames();
    place.pass_over_a_drop();
    assert_eq!(deliver_on_time(&mut place, 11), 11);
}

#[test]
fn one_drop_told_of_that_stands_for_several_frames_is_measured() {
    let mut place = place_after_steady_frames();
    place.pass_over_a_drop();
    assert_eq!(deliver_on_time(&mut place, 14), 14);
}

#[test]
fn before_the_cameras_interval_is_known_only_the_drops_told_of_are_counted() {
    let mut place = PlaceInTheCamerasSequence::default();
    assert_eq!(deliver_on_time(&mut place, 0), 0);
    assert_eq!(deliver_on_time(&mut place, 5), 1);
    place.pass_over_a_drop();
    assert_eq!(deliver_on_time(&mut place, 7), 3);
}

#[test]
fn a_drop_told_of_is_counted_though_the_presentation_time_slipped_back() {
    let mut place = place_after_steady_frames();
    place.pass_over_a_drop();
    let slipped_back = deliver_with_its_time_slipped(&mut place, 11, -FRAME_INTERVAL_NS);
    assert_eq!(slipped_back, 11);
}

#[test]
fn frames_dropped_around_one_with_no_presentation_time_are_counted_at_the_next_with_one() {
    let mut place = place_after_steady_frames();
    let with_no_time = place.of_a_delivered_frame(None, 13 * FRAME_INTERVAL_NS + DELIVERY_DELAY_NS);
    assert_eq!((with_no_time, deliver_on_time(&mut place, 16)), (10, 16));
}

/// Fail-without-fix: a camera that slows, as in low light, skips a tick at every frame for as
/// long as it stays slow.
#[test]
fn a_camera_that_slows_is_followed_within_a_few_frames() {
    for slower_frame_interval_ns in [45_454_545, 50_000_000, 66_666_667, 133_333_333] {
        for most_jitter_ns in [0, 1_000_000, 4_000_000] {
            let mut place = place_after_steady_frames();
            let mut last_place = STEADY_FRAMES as u64 - 1;
            for frame in 1..=1_000 {
                let captured_ns = (STEADY_FRAMES - 1) * FRAME_INTERVAL_NS
                    + frame * slower_frame_interval_ns
                    + jitter_ns(frame, most_jitter_ns);
                let next_place = place
                    .of_a_delivered_frame(Some(captured_ns), captured_ns + DELIVERY_DELAY_NS);
                assert!(
                    frame <= 9 || next_place == last_place + 1,
                    "frame {frame} at {slower_frame_interval_ns} ns, {most_jitter_ns} ns of jitter"
                );
                last_place = next_place;
            }
        }
    }
}

/// Fail-without-fix: a machine too busy for every third frame reads as a slower camera, and the
/// beat falls behind it.
#[test]
fn drops_are_counted_and_nothing_else_through_the_jitter_of_presentation_times() {
    for one_dropped_in in [23, 3] {
        let mut place = place_after_steady_frames();
        for frame in (STEADY_FRAMES..5_000).filter(|frame| frame % one_dropped_in != 0) {
            let captured_ns = frame * FRAME_INTERVAL_NS;
            let presentation_ns = captured_ns + jitter_ns(frame, 2_000_000);
            let placed = place.of_a_delivered_frame(Some(presentation_ns), captured_ns + 5_000_000);
            assert_eq!(placed, frame as u64, "one dropped in {one_dropped_in}");
        }
    }
}

#[test]
fn the_delegate_answers_for_each_frame_the_session_delivers_and_each_it_drops() {
    let delegate_class = TatolabCameraSampleBufferDelegate::class();
    for selector in [
        sel!(captureOutput:didOutputSampleBuffer:fromConnection:),
        sel!(captureOutput:didDropSampleBuffer:fromConnection:),
    ] {
        assert!(
            delegate_class.instance_method(selector).is_some(),
            "AVFoundation calls {selector} only on a delegate that implements it"
        );
    }
}

#[test]
fn a_frame_the_capture_stopped_under_is_neither_written_nor_reported_written() {
    let is_delivering = AtomicBool::new(true);
    let mut frames_written = 0;
    let mut publish = |is_delivering: &AtomicBool| {
        publish_unless_the_capture_stopped(is_delivering, || {
            frames_written += 1;
            Ok(())
        })
    };

    let while_delivering = publish(&is_delivering);
    is_delivering.store(false, Ordering::Release);
    let once_stopped = publish(&is_delivering);

    assert_eq!(while_delivering, Ok(()));
    assert_eq!(once_stopped, Err(NoFramePublished::TheCaptureStopped));
    assert_eq!(frames_written, 1);
}
