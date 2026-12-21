// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn frame_of(pixels: &[[u8; 3]]) -> Rgba8Image {
    let rgba_bytes = pixels
        .iter()
        .flat_map(|[red, green, blue]| [*red, *green, *blue, 0xFF])
        .collect();
    Rgba8Image::from_rgba_bytes(pixels.len() as u32, 1, rgba_bytes).unwrap()
}

fn every_pixel_of(frame_count: usize, pixel_count: u32) -> Vec<ScoredPixels> {
    vec![ScoredPixels::every_pixel(pixel_count, 1); frame_count]
}

/// Fail-without-fix: measure change over every pixel, and a moving camera's real motion buries
/// the shimmer of a region that should hold still.
#[test]
fn only_the_pixels_the_reference_holds_still_measure_the_captures_change() {
    // Pixel 0 holds still in the reference; pixel 1 moves.
    let reference = [
        frame_of(&[[100, 100, 100], [0, 0, 0]]),
        frame_of(&[[100, 100, 100], [255, 255, 255]]),
    ];
    // The capture shimmers by 51 on pixel 0 and follows the motion on pixel 1.
    let capture = [
        frame_of(&[[100, 100, 100], [0, 0, 0]]),
        frame_of(&[[151, 151, 151], [255, 255, 255]]),
    ];

    let change = StillRegionChange::between(&reference, &capture, &every_pixel_of(2, 2)).unwrap();

    assert!(
        (change.mean_luma_change - 0.2).abs() < 1e-9,
        "{}",
        change.mean_luma_change
    );
    assert!((change.still_pixel_share - 0.5).abs() < 1e-9);
}

#[test]
fn a_pixel_the_presenter_covers_in_either_frame_is_left_out() {
    let reference = vec![frame_of(&[[100, 100, 100], [100, 100, 100]]); 2];
    let capture = [
        frame_of(&[[100, 100, 100], [100, 100, 100]]),
        frame_of(&[[100, 100, 100], [200, 200, 200]]),
    ];
    let presenter_on_pixel_1_in_frame_0 =
        ScoredPixels::outside_the_presenter_mask(&frame_of(&[[0, 0, 0], [255, 255, 255]]));
    let scored = [
        presenter_on_pixel_1_in_frame_0,
        ScoredPixels::every_pixel(2, 1),
    ];

    let change = StillRegionChange::between(&reference, &capture, &scored).unwrap();

    assert_eq!(change.mean_luma_change, 0.0);
}

#[test]
fn clips_of_different_lengths_or_with_nothing_still_are_refused() {
    let frame = frame_of(&[[0, 0, 0]]);
    let flashing = [frame_of(&[[0, 0, 0]]), frame_of(&[[255, 255, 255]])];

    assert!(
        StillRegionChange::between(
            &[frame.clone(), frame.clone()],
            std::slice::from_ref(&frame),
            &every_pixel_of(2, 1)
        )
        .is_err()
    );
    assert!(StillRegionChange::between(&flashing, &flashing, &every_pixel_of(2, 1)).is_err());
}

#[test]
fn frame_times_spread_by_nearest_rank() {
    let mut frame_times: Vec<f64> = (1..=100).map(f64::from).collect();
    frame_times.reverse();

    let spread = FrameTimeSpread::of(&frame_times, ProjectBeat::DEFAULT).unwrap();

    assert_eq!(spread.percentiles.frame_count, 100);
    assert_eq!(spread.percentiles.median_ms, 50.0);
    assert_eq!(spread.percentiles.ninety_ninth_percentile_ms, 99.0);
    assert_eq!(spread.percentiles.worst_ms, 100.0);
}

/// Mental-revert: a frame inside a 16 ms interval counts 16 ms on screen, though Scene Render
/// draws once on each tick of the 60/1 beat.
#[test]
fn frames_inside_a_tick_of_the_beat_take_the_tick_on_screen() {
    let period_ms = 1_000.0 / 60.0;
    let spread = FrameTimeSpread::of(&[10.0, 16.0, 12.0, 3.0], ProjectBeat::DEFAULT).unwrap();

    assert!(
        (spread.mean_on_screen_frame_ms - period_ms).abs() < 1e-6,
        "{}",
        spread.mean_on_screen_frame_ms
    );
}

/// Mental-revert: charging each frame at least a tick reads 21 ms and 10 ms frames as
/// (21 + 16.67) / 2 = 18.83 ms, 53.1 fps. On the beat the 10 ms frame starts at once after the
/// overrun and ends before the next tick, so the two together take two ticks: 60 fps.
#[test]
fn a_short_frame_after_an_overrun_is_on_screen_for_less_than_a_tick() {
    let spread =
        FrameTimeSpread::of(&[21.0, 10.0, 21.0, 10.0, 21.0, 10.0], ProjectBeat::DEFAULT).unwrap();

    assert!(
        (spread.on_screen_fps() - 60.0).abs() < 1e-3,
        "{}",
        spread.on_screen_fps()
    );
}

/// A frame that runs past two ticks is followed by the next at once, with no tick caught up.
#[test]
fn frames_longer_than_a_tick_take_their_own_time_on_screen() {
    let spread = FrameTimeSpread::of(&[40.0, 40.0, 40.0], ProjectBeat::DEFAULT).unwrap();

    assert!(
        (spread.mean_on_screen_frame_ms - 40.0).abs() < 1e-6,
        "{}",
        spread.mean_on_screen_frame_ms
    );
}

/// A run on a 30/1 beat is scored on that beat: a 10 ms frame waits for the next tick, 33.3 ms
/// on.
///
/// Mental-revert: score every run on the default beat, and a 30/1 run's 10 ms frames read
/// 16.7 ms apart, 60 fps it never drew at.
#[test]
fn frames_are_scored_on_the_beat_their_run_was_on() {
    let thirty = parse_a_beat("30/1").unwrap();
    let spread = FrameTimeSpread::of(&[10.0, 10.0, 10.0], thirty).unwrap();

    assert!((spread.beat_period_ms - 1_000.0 / 30.0).abs() < 1e-9);
    assert!(
        (spread.mean_on_screen_frame_ms - 1_000.0 / 30.0).abs() < 1e-6,
        "{}",
        spread.mean_on_screen_frame_ms
    );
    let on_the_default = FrameTimeSpread::of(&[10.0, 10.0, 10.0], ProjectBeat::DEFAULT).unwrap();
    assert!((on_the_default.mean_on_screen_frame_ms - 1_000.0 / 60.0).abs() < 1e-6);
}

#[test]
fn a_beat_is_read_as_frames_over_seconds() {
    assert_eq!(
        parse_a_beat("60000/1001").unwrap(),
        ProjectBeat::new(60_000, 1001).unwrap()
    );
    assert_eq!(parse_a_beat("60/1").unwrap(), ProjectBeat::DEFAULT);
    assert!(parse_a_beat("60").is_err());
    assert!(parse_a_beat("0/1").is_err());
}

#[test]
fn no_frame_times_or_a_negative_one_is_refused() {
    assert!(FrameTimeSpread::of(&[], ProjectBeat::DEFAULT).is_err());
    assert!(FrameTimeSpread::of(&[16.0, -1.0], ProjectBeat::DEFAULT).is_err());
    assert!(FrameTimeSpread::of(&[16.0, f64::NAN], ProjectBeat::DEFAULT).is_err());
}

#[test]
fn a_thumbnail_averages_the_luma_of_each_block() {
    let frame = frame_of(&[[0, 0, 0], [255, 255, 255], [100, 100, 100]]);

    let thumbnail = luma_thumbnail(&frame, 2);

    assert_eq!(thumbnail.len(), 2);
    assert!((thumbnail[0] - 127.5).abs() < 1e-9);
    assert!((thumbnail[1] - 100.0).abs() < 1e-9);
}

/// Fail-without-fix: grade a looping capture from its first frame and every frame is compared
/// with a reference frame from elsewhere on the camera's path.
#[test]
fn the_capture_run_that_matches_the_reference_clip_is_found_mid_loop() {
    let reference: Vec<Vec<f64>> = (0..4).map(|frame| vec![f64::from(frame) * 10.0]).collect();
    // The loop was captured from its third frame: 20, 30, then 0, 10, 20, 30.
    let capture: Vec<Vec<f64>> = [20.0, 30.0, 0.0, 10.0, 21.0, 30.0]
        .into_iter()
        .map(|luma| vec![luma])
        .collect();

    assert_eq!(best_aligned_capture_start(&reference, &capture).unwrap(), 2);
}

#[test]
fn a_capture_shorter_than_the_reference_clip_is_refused() {
    let reference = vec![vec![0.0]; 3];

    assert!(best_aligned_capture_start(&reference, &vec![vec![0.0]; 2]).is_err());
}
