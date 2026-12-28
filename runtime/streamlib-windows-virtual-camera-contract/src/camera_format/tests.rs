// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn sizes(formats: &[CameraFormat]) -> Vec<(u32, u32)> {
    let mut sizes: Vec<_> = formats
        .iter()
        .map(|format| (format.width, format.height))
        .collect();
    sizes.dedup();
    sizes
}

fn yuy2_720p_at(picture_interval: i64) -> CameraFormatAtARate {
    CameraFormatAtARate {
        format: formats_offered(None)[0],
        picture_interval,
    }
}

#[test]
fn a_projects_own_size_is_offered_first_and_once() {
    let always = sizes(&formats_offered(None));
    assert_eq!(always[0], (1280, 720));

    let with_a_project = sizes(&formats_offered(Some((2560, 1440))));
    assert_eq!(with_a_project[0], (2560, 1440));
    assert_eq!(with_a_project[1..], always[..]);

    let of_a_size_always_offered = sizes(&formats_offered(Some((640, 480))));
    assert_eq!(of_a_size_always_offered[0], (640, 480));
    assert_eq!(of_a_size_always_offered.len(), always.len());
}

#[test]
fn a_projects_size_no_layout_takes_is_left_out() {
    for size in [(1366, 768), (1280, 721), (0, 0), (8192, 4320)] {
        assert_eq!(formats_offered(Some(size)), formats_offered(None));
    }
}

#[test]
fn the_header_of_720p_yuy2_is_the_one_windows_documents() {
    let header = yuy2_720p_at(DEFAULT_PICTURE_INTERVAL).video_info_header();
    assert_eq!(header[40..48], 333_333_i64.to_le_bytes());
    assert_eq!(header[48..52], 40_u32.to_le_bytes());
    assert_eq!(header[52..56], 1280_i32.to_le_bytes());
    assert_eq!(header[56..60], 720_i32.to_le_bytes());
    assert_eq!(header[60..64], [1, 0, 16, 0]);
    assert_eq!(header[64..68], *b"YUY2");
    assert_eq!(header[68..72], 1_843_200_u32.to_le_bytes());
}

#[test]
fn every_offered_format_is_read_back_from_its_own_header() {
    let offered = formats_offered(Some((2560, 1440)));
    for format in &offered {
        let named = CameraFormatAtARate {
            format: *format,
            picture_interval: 400_000,
        };
        assert_eq!(
            CameraFormatAtARate::of_video_info_header(&named.video_info_header(), &offered),
            Some(named)
        );
    }
}

#[test]
fn a_rate_out_of_reach_becomes_the_nearest_and_none_the_default() {
    let offered = formats_offered(None);
    for (asked, given) in [
        (0, DEFAULT_PICTURE_INTERVAL),
        (-5, DEFAULT_PICTURE_INTERVAL),
        (1, SHORTEST_PICTURE_INTERVAL),
        (i64::MAX, LONGEST_PICTURE_INTERVAL),
    ] {
        assert_eq!(
            CameraFormatAtARate::of_video_info_header(
                &yuy2_720p_at(asked).video_info_header(),
                &offered
            ),
            Some(yuy2_720p_at(given))
        );
    }
}

#[test]
fn a_header_naming_anything_else_is_refused() {
    let offered = formats_offered(None);
    let header = yuy2_720p_at(DEFAULT_PICTURE_INTERVAL).video_info_header();
    let refused =
        |header: &[u8]| CameraFormatAtARate::of_video_info_header(header, &offered).is_none();
    let with = |at: usize, bytes: &[u8]| {
        let mut changed = header;
        changed[at..at + bytes.len()].copy_from_slice(bytes);
        changed
    };
    assert!(refused(&header[..87]), "cut short");
    assert!(refused(&with(offset::BITMAP_COMPRESSION, b"MJPG")));
    assert!(refused(&with(
        offset::BITMAP_WIDTH,
        &1284_i32.to_le_bytes()
    )));
    assert!(refused(&with(
        offset::BITMAP_HEIGHT,
        &i32::MIN.to_le_bytes()
    )));
    assert!(
        refused(&with(offset::TARGET_RECTANGLE + 8, &640_i32.to_le_bytes())),
        "a part of the picture"
    );
    assert!(!refused(&with(
        offset::BITMAP_HEIGHT,
        &(-720_i32).to_le_bytes()
    )));
}
