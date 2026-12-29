// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn format(pixel_layout: PixelLayout, width: u32, height: u32) -> CameraFormat {
    CameraFormat {
        pixel_layout,
        width,
        height,
    }
}

fn a_picture(width: u32, height: u32, macropixel_at: impl Fn(u32, u32) -> [u8; 4]) -> YuyvPicture {
    YuyvPicture {
        width,
        height,
        macropixels: (0..height)
            .flat_map(|y| (0..width / 2).map(move |x| (x, y)))
            .map(|(x, y)| u32::from_le_bytes(macropixel_at(x, y)))
            .collect(),
    }
}

fn drawn(source: &YuyvPicture, format: CameraFormat) -> Vec<u8> {
    let mut drawn = vec![0; format.picture_bytes()];
    assert!(CameraPictureDrawer::default().draw(source, format, &mut drawn));
    drawn
}

#[test]
fn a_picture_of_the_formats_own_size_is_copied_as_it_is() {
    let source = a_picture(4, 2, |x, y| [x as u8, 10 + y as u8, 20, 30 + x as u8]);
    assert_eq!(
        drawn(&source, format(PixelLayout::Yuy2, 4, 2)),
        [0, 10, 20, 30, 1, 10, 20, 31, 0, 11, 20, 30, 1, 11, 20, 31]
    );
}

#[test]
fn nv12_holds_the_luma_then_each_row_pairs_mean_chroma() {
    let source = a_picture(4, 2, |x, y| {
        [(x * 2) as u8, (100 + y * 10) as u8, (x * 2 + 1) as u8, 200]
    });
    assert_eq!(
        drawn(&source, format(PixelLayout::Nv12, 4, 2)),
        [0, 1, 2, 3, 0, 1, 2, 3, 105, 200, 105, 200]
    );
}

#[test]
fn a_picture_of_another_shape_is_whole_centered_and_on_black() {
    let source = a_picture(8, 8, |_, _| [200, 90, 200, 160]);
    let wide = drawn(&source, format(PixelLayout::Yuy2, 32, 16));
    let macropixel = |x: usize, y: usize| &wide[y * 64 + x * 4..][..4];
    for y in 0..16 {
        for x in 0..16 {
            let expected = if (4..12).contains(&x) {
                [200, 90, 200, 160]
            } else {
                BLACK.macropixel().to_le_bytes()
            };
            assert_eq!(macropixel(x, y), expected, "macropixel {x}, {y}");
        }
    }

    let tall = drawn(&source, format(PixelLayout::Yuy2, 8, 16));
    assert_eq!(tall[..4], BLACK.macropixel().to_le_bytes());
    assert_eq!(tall[8 * 16..][..4], [200, 90, 200, 160]);
}

#[test]
fn scaling_keeps_left_left_and_top_top() {
    let source = a_picture(64, 64, |x, y| {
        let luma = |x: u32| (x + y) as u8;
        [luma(x * 2), 128, luma(x * 2 + 1), 128]
    });
    let smaller = drawn(&source, format(PixelLayout::Nv12, 32, 32));
    let luma = |x: usize, y: usize| i32::from(smaller[y * 32 + x]);
    for y in 0..32 {
        for x in 0..32 {
            let expected = (x * 2 + y * 2 + 1) as i32;
            assert!((luma(x, y) - expected).abs() <= 1, "pixel {x}, {y}");
        }
    }
}

#[test]
fn every_size_draws_in_every_offered_format_without_a_panic() {
    let mut drawer = CameraPictureDrawer::default();
    for (width, height) in [
        (2, 1),
        (2, 4096),
        (4096, 1),
        (1366, 768),
        (2160, 3840),
        (6, 5),
    ] {
        let source = a_picture(width, height, |_, _| [1, 2, 3, 4]);
        for format in crate::camera_format::formats_offered(Some((width, height))) {
            let mut drawn = vec![0; format.picture_bytes()];
            assert!(drawer.draw(&source, format, &mut drawn));
        }
    }
}

#[test]
fn a_buffer_too_short_or_a_picture_cut_short_draws_nothing() {
    let format = format(PixelLayout::Yuy2, 4, 2);
    let source = a_picture(4, 2, |_, _| [1, 2, 3, 4]);
    let mut short = [0; 15];
    assert!(!CameraPictureDrawer::default().draw(&source, format, &mut short));
    assert_eq!(short, [0; 15]);

    let cut_short = YuyvPicture {
        macropixels: vec![0; 3],
        ..source
    };
    assert!(!CameraPictureDrawer::default().draw(&cut_short, format, &mut [0; 16]));
}

#[test]
fn the_still_card_is_the_mark_centered_on_dark_blue() {
    for (width, height) in [(1280, 720), (320, 240), (720, 1280)] {
        let card = still_card(width, height).unwrap();
        let color_at = |x: u32, y: u32| card.macropixels[(y * width / 2 + x / 2) as usize];
        let (center_x, center_y) = (width / 2, height / 2);
        let mark_side = width.min(height) / 3;
        assert_eq!(color_at(0, 0), CARD_BACKGROUND.macropixel());
        assert_eq!(color_at(center_x, center_y), MARK_WHITE.macropixel());
        assert_eq!(
            color_at(center_x - mark_side / 4, center_y + mark_side / 8),
            MARK_BLUE.macropixel()
        );
        assert_eq!(
            color_at(center_x - mark_side / 2, center_y - mark_side / 2),
            CARD_BACKGROUND.macropixel(),
            "the mark's corners are round"
        );
    }
    assert!(still_card(3, 2).is_none());
}
