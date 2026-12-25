// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn offered(
    pixel_layout: NativeCameraPixelLayout,
    (width, height): (u32, u32),
    frames_per_second: u32,
) -> NativeCameraFormat {
    NativeCameraFormat {
        native_media_type_index: 0,
        pixel_layout,
        width,
        height,
        frame_rate: (frames_per_second, 1),
    }
}

/// A USB 2 webcam sends full HD at full speed only as MJPEG.
///
/// Mental revert: rank the pixel layout above the frame rate, and that webcam opens at five
/// frames a second.
#[test]
fn at_the_largest_size_the_fastest_format_wins_though_it_is_mjpeg() {
    let formats = [
        offered(NativeCameraPixelLayout::Yuy2, (1280, 720), 10),
        offered(NativeCameraPixelLayout::Yuy2, (1920, 1080), 5),
        offered(NativeCameraPixelLayout::Mjpeg, (1920, 1080), 30),
        offered(NativeCameraPixelLayout::Mjpeg, (3840, 2160), 30),
    ];
    assert_eq!(
        best_native_format_within(&formats, 1920, 1080),
        Some(formats[2])
    );
}

#[test]
fn at_one_size_and_rate_the_layout_with_the_least_to_decode_wins() {
    let formats = [
        offered(NativeCameraPixelLayout::Mjpeg, (640, 480), 30),
        offered(NativeCameraPixelLayout::Yuy2, (640, 480), 30),
        offered(NativeCameraPixelLayout::Nv12, (640, 480), 30),
    ];
    assert_eq!(
        best_native_format_within(&formats, 1920, 1080),
        Some(formats[2])
    );
}

#[test]
fn a_camera_with_no_format_within_the_cap_has_none() {
    let formats = [offered(NativeCameraPixelLayout::Nv12, (1920, 1080), 30)];
    assert_eq!(best_native_format_within(&formats, 640, 480), None);
    assert_eq!(best_native_format_within(&[], 640, 480), None);
}

#[test]
fn a_fractional_rate_rounds_and_a_missing_one_names_none() {
    let at_rate = |frame_rate| NativeCameraFormat {
        frame_rate,
        ..offered(NativeCameraPixelLayout::Nv12, (640, 480), 0)
    };
    assert_eq!(at_rate((30_000, 1_001)).frames_per_second(), Some(30));
    assert_eq!(at_rate((0, 1)).frames_per_second(), None);
    assert_eq!(at_rate((30, 0)).frames_per_second(), None);
}
