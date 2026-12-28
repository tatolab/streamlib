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

#[test]
fn a_displays_longer_rows_are_read_and_anything_else_it_names_is_refused() {
    let format = formats_offered(None)[0];
    let named = yuy2_720p_at(DEFAULT_PICTURE_INTERVAL).video_info_header();
    let with = |changes: &[(usize, &[u8])]| {
        let mut changed = named;
        for (at, bytes) in changes {
            changed[*at..at + bytes.len()].copy_from_slice(bytes);
        }
        format.pixels_a_row_named_by(&changed)
    };
    assert_eq!(with(&[]), Some(1280));
    let rows_of_1536: (usize, &[u8]) = (offset::BITMAP_WIDTH, &1536_i32.to_le_bytes());
    assert_eq!(with(&[rows_of_1536]), Some(1536));
    let whole_picture = [0_i32, 0, 1280, 720].map(i32::to_le_bytes).concat();
    assert_eq!(
        with(&[rows_of_1536, (offset::TARGET_RECTANGLE, &whole_picture)]),
        Some(1536)
    );
    let another_size = [0_i32, 0, 1536, 720].map(i32::to_le_bytes).concat();
    for refused in [
        [rows_of_1536, (offset::TARGET_RECTANGLE, &another_size)],
        [rows_of_1536, (offset::BITMAP_COMPRESSION, b"NV12")],
        [
            rows_of_1536,
            (offset::BITMAP_HEIGHT, &719_i32.to_le_bytes()),
        ],
        [
            rows_of_1536,
            (offset::BITMAP_WIDTH, &1278_i32.to_le_bytes()),
        ],
        [
            rows_of_1536,
            (offset::BITMAP_WIDTH, &1276_i32.to_le_bytes()),
        ],
        [
            rows_of_1536,
            (offset::BITMAP_WIDTH, &(-1536_i32).to_le_bytes()),
        ],
        [
            rows_of_1536,
            (offset::BITMAP_WIDTH, &i32::MAX.to_le_bytes()),
        ],
    ] {
        assert_eq!(with(&refused), None, "{refused:?}");
    }
    assert_eq!(format.pixels_a_row_named_by(&named[..87]), None);
}

#[test]
fn rows_are_moved_apart_whole_and_only_where_there_is_room() {
    let format = |pixel_layout| CameraFormat {
        pixel_layout,
        width: 4,
        height: 2,
    };
    let mut yuy2: Vec<u8> = (1..=24).collect();
    assert!(format(PixelLayout::Yuy2).move_packed_rows_apart(&mut yuy2, 6));
    assert_eq!(yuy2[..8], [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(yuy2[12..20], [9, 10, 11, 12, 13, 14, 15, 16]);

    let mut nv12: Vec<u8> = (1..=18).collect();
    assert!(format(PixelLayout::Nv12).move_packed_rows_apart(&mut nv12, 6));
    assert_eq!(
        [&nv12[..4], &nv12[6..10], &nv12[12..16]].concat(),
        (1..=12).collect::<Vec<u8>>()
    );

    let mut packed = vec![7; 16];
    assert!(format(PixelLayout::Yuy2).move_packed_rows_apart(&mut packed, 4));
    assert_eq!(packed, [7; 16]);
    assert!(!format(PixelLayout::Yuy2).move_packed_rows_apart(&mut packed, 6));
    assert!(!format(PixelLayout::Yuy2).move_packed_rows_apart(&mut packed, 2));
}
