// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn picture_of(
    pixel_width: u32,
    pixel_height: u32,
    pixel: impl Fn(u32, u32) -> [u8; 3],
) -> Rgba8Image {
    let rgba_bytes = (0..pixel_height)
        .flat_map(|y| (0..pixel_width).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let [red, green, blue] = pixel(x, y);
            [red, green, blue, 0xFF]
        })
        .collect();
    Rgba8Image::from_rgba_bytes(pixel_width, pixel_height, rgba_bytes).unwrap()
}

fn checkerboard(x: u32, y: u32) -> [u8; 3] {
    if (x / 4 + y / 4).is_multiple_of(2) {
        [200, 180, 160]
    } else {
        [40, 50, 60]
    }
}

#[test]
fn a_capture_identical_to_its_reference_scores_no_flip_error_and_full_ssim() {
    let reference = picture_of(32, 24, checkerboard);
    let scores =
        PictureScores::of(&reference, &reference, &ScoredPixels::every_pixel(32, 24)).unwrap();

    assert_eq!(scores.flip, 0.0);
    assert!(
        (scores.structural_similarity - 1.0).abs() < 1e-9,
        "{}",
        scores.structural_similarity
    );
}

/// Fail-without-fix: score the presenter's card, and every capture with a presenter in it reads
/// as wrong where the references, rendered without one, show the set behind it.
#[test]
fn a_difference_under_the_presenter_mask_is_left_out_of_both_scores() {
    let reference = picture_of(128, 64, checkerboard);
    let capture_with_a_presenter = picture_of(128, 64, |x, y| {
        if x < 16 {
            [255, 0, 255]
        } else {
            checkerboard(x, y)
        }
    });
    let mask = picture_of(
        128,
        64,
        |x, _| if x < 16 { [255, 255, 255] } else { [0, 0, 0] },
    );

    let unmasked = PictureScores::of(
        &reference,
        &capture_with_a_presenter,
        &ScoredPixels::every_pixel(128, 64),
    )
    .unwrap();
    let masked = PictureScores::of(
        &reference,
        &capture_with_a_presenter,
        &ScoredPixels::outside_the_presenter_mask(&mask),
    )
    .unwrap();

    assert!(unmasked.flip > 0.05, "{}", unmasked.flip);
    // FLIP's filters spread the card's error a few pixels past the mask's edge, so the masked
    // score is small rather than zero.
    assert!(
        masked.flip < unmasked.flip / 4.0,
        "{} against {}",
        masked.flip,
        unmasked.flip
    );
    assert!(masked.structural_similarity > unmasked.structural_similarity);
    assert_eq!(
        &masked.flip_error_map.rgba_bytes[..4],
        &[LEFT_OUT_GRAY, LEFT_OUT_GRAY, LEFT_OUT_GRAY, 0xFF]
    );
}

#[test]
fn a_darker_capture_scores_worse_than_a_slightly_darker_one() {
    let reference = picture_of(32, 24, checkerboard);
    let darkened = |by: u8| {
        picture_of(32, 24, move |x, y| {
            checkerboard(x, y).map(|channel| channel.saturating_sub(by))
        })
    };
    let every_pixel = ScoredPixels::every_pixel(32, 24);

    let slightly = PictureScores::of(&reference, &darkened(5), &every_pixel).unwrap();
    let much = PictureScores::of(&reference, &darkened(60), &every_pixel).unwrap();

    assert!(much.flip > slightly.flip);
    assert!(much.structural_similarity < slightly.structural_similarity);
}

#[test]
fn pictures_of_different_extents_or_a_mask_covering_everything_are_refused() {
    let reference = picture_of(32, 24, checkerboard);
    let smaller = picture_of(16, 24, checkerboard);
    let all_white = picture_of(32, 24, |_, _| [255, 255, 255]);

    assert!(PictureScores::of(&reference, &smaller, &ScoredPixels::every_pixel(32, 24)).is_err());
    assert!(
        PictureScores::of(
            &reference,
            &reference,
            &ScoredPixels::outside_the_presenter_mask(&all_white)
        )
        .is_err()
    );
}
