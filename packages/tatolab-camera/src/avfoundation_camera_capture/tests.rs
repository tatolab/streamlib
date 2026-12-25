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
