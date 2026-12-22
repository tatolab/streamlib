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

#[test]
fn a_frame_the_session_dropped_takes_its_place_in_the_cameras_sequence() {
    let mut place = PlaceInTheCamerasSequence::default();
    let first_delivered = place.of_a_delivered_frame(0);
    place.pass_over_a_drop(FramesOneDropStandsFor::One);
    let delivered_after_the_drop = place.of_a_delivered_frame(2 * FRAME_INTERVAL_NS);
    assert_eq!((first_delivered, delivered_after_the_drop), (0, 2));
}

#[test]
fn a_slip_of_a_presentation_time_moves_no_frame_in_the_cameras_sequence() {
    let mut place = PlaceInTheCamerasSequence::default();
    let places =
        [0, 1, 2, 9, 10].map(|frame| place.of_a_delivered_frame(frame * FRAME_INTERVAL_NS));
    assert_eq!(places, [0, 1, 2, 3, 4]);
}

#[test]
fn a_drop_of_an_unknown_number_of_frames_is_measured_by_the_times_around_it() {
    let mut place = PlaceInTheCamerasSequence::default();
    place.of_a_delivered_frame(0);
    place.of_a_delivered_frame(FRAME_INTERVAL_NS);
    place.pass_over_a_drop(FramesOneDropStandsFor::AnUnknownNumber);
    let jitter_ns = 4_000_000;
    let delivered_after_three_were_lost =
        place.of_a_delivered_frame(5 * FRAME_INTERVAL_NS + jitter_ns);
    let the_one_after_it = place.of_a_delivered_frame(6 * FRAME_INTERVAL_NS);
    assert_eq!((delivered_after_three_were_lost, the_one_after_it), (5, 6));
}

#[test]
fn a_slip_just_before_a_drop_of_an_unknown_number_of_frames_leaves_the_count_true() {
    let mut place = PlaceInTheCamerasSequence::default();
    for frame in [0, 1, 2, 9] {
        place.of_a_delivered_frame(frame * FRAME_INTERVAL_NS);
    }
    place.pass_over_a_drop(FramesOneDropStandsFor::AnUnknownNumber);
    assert_eq!(place.of_a_delivered_frame(13 * FRAME_INTERVAL_NS), 7);
}

#[test]
fn a_drop_of_an_unknown_number_of_frames_before_any_interval_is_known_counts_as_one() {
    let mut place = PlaceInTheCamerasSequence::default();
    place.of_a_delivered_frame(0);
    place.pass_over_a_drop(FramesOneDropStandsFor::AnUnknownNumber);
    assert_eq!(place.of_a_delivered_frame(5 * FRAME_INTERVAL_NS), 2);
}

/// A sample buffer of no image, as AVFoundation hands the delegate a drop,
/// `reason` attached.
fn a_dropped_sample_buffer(reason: &objc2_core_foundation::CFString) -> CFRetained<CMSampleBuffer> {
    use objc2_core_media::{
        CMSetAttachment, kCMAttachmentMode_ShouldPropagate,
        kCMSampleBufferAttachmentKey_DroppedFrameReason,
    };
    let mut created = std::ptr::null_mut();
    // SAFETY: an empty sample buffer names no data, format or timing, and
    // `created` is a valid out-pointer.
    let status = unsafe {
        CMSampleBuffer::create(
            None,
            None,
            true,
            None,
            std::ptr::null_mut(),
            None,
            0,
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            std::ptr::NonNull::from(&mut created),
        )
    };
    assert_eq!(status, 0);
    // SAFETY: a successful create returns one retained sample buffer.
    let sample_buffer =
        unsafe { CFRetained::from_raw(std::ptr::NonNull::new(created).expect("a sample buffer")) };
    // SAFETY: a string attached under a CoreMedia-exported key.
    unsafe {
        CMSetAttachment(
            &sample_buffer,
            kCMSampleBufferAttachmentKey_DroppedFrameReason,
            Some(reason),
            kCMAttachmentMode_ShouldPropagate,
        )
    };
    sample_buffer
}

#[test]
fn a_drop_stands_for_an_unknown_number_only_at_a_discontinuity() {
    use objc2_core_media::{
        kCMSampleBufferDroppedFrameReason_Discontinuity,
        kCMSampleBufferDroppedFrameReason_FrameWasLate,
    };
    // SAFETY: both are CoreMedia-exported constants.
    let (discontinuity, late) = unsafe {
        (
            kCMSampleBufferDroppedFrameReason_Discontinuity,
            kCMSampleBufferDroppedFrameReason_FrameWasLate,
        )
    };
    assert_eq!(
        [discontinuity, late]
            .map(|reason| FramesOneDropStandsFor::stated_by(&a_dropped_sample_buffer(reason))),
        [
            FramesOneDropStandsFor::AnUnknownNumber,
            FramesOneDropStandsFor::One
        ]
    );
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
