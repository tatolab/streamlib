// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const LONG: usize = 1_000;
const ONLY_THE_HIGHEST: Loudness = Loudness {
    before: [0.0, 0.0, 1.0],
    after: [0.0, 0.0, 1.0],
};

/// A file that climbs by one a sample, in the highest band, and is silent in the others.
fn a_climb() -> [Vec<i16>; BANDS] {
    let climb = (1..=LONG as i16).chain([1]).collect();
    [vec![0; LONG / 2 + 1], vec![0; LONG / 2 + 1], climb]
}

fn heard(first: f64, last: f64, loops: bool) -> HeardByAnEar {
    HeardByAnEar {
        starts: [0, 0],
        length: LONG,
        loops,
        first,
        last,
        sounds_from: f64::NEG_INFINITY,
        sounds_until: f64::INFINITY,
        starts_mid_file: false,
        loudness: ONLY_THE_HIGHEST,
    }
}

fn mixed_of(sounds: &[HeardSound], count: usize) -> MixedBlock {
    let held = a_climb();
    mixed(held.each_ref().map(Vec::as_slice), sounds, count).expect("it is held")
}

fn left_of(ear: HeardByAnEar, count: usize) -> Vec<f32> {
    let sound = HeardSound {
        ears: [ear; 2],
        echoed: Loudness::default(),
    };
    let [left, _] = mixed_of(&[sound], count).ears;
    left
}

#[test]
fn a_sound_is_read_between_its_samples_whichever_way_it_goes() {
    assert_eq!(
        left_of(heard(10.5, 14.5, false), 4),
        [11.5, 12.5, 13.5, 14.5]
    );
    assert_eq!(
        left_of(heard(14.5, 10.5, false), 4),
        [15.5, 14.5, 13.5, 12.5]
    );
}

#[test]
fn a_loop_starts_over_past_its_end_and_any_other_sound_is_silent_there() {
    let end = LONG as f64;
    assert_eq!(
        left_of(heard(end - 2.0, end + 2.0, true), 4),
        [999.0, 1000.0, 1.0, 2.0]
    );
    assert_eq!(
        left_of(heard(end - 2.0, end + 2.0, false), 4),
        [999.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(left_of(heard(-2.0, 2.0, false), 4), [0.0, 0.0, 1.0, 2.0]);
    assert_eq!(
        left_of(heard(-2.0, 2.0, true), 4),
        [999.0, 1000.0, 1.0, 2.0]
    );
}

#[test]
fn loudness_goes_evenly_over_the_block_at_each_ear_and_into_the_echo() {
    let level = |before: f32, after: f32| Loudness {
        before: [0.0, 0.0, before],
        after: [0.0, 0.0, after],
    };
    let still = heard(0.0, 0.0, false);
    let sound = HeardSound {
        ears: [
            HeardByAnEar {
                loudness: level(0.0, 1.0),
                ..still
            },
            HeardByAnEar {
                loudness: level(2.0, 0.0),
                ..still
            },
        ],
        echoed: level(4.0, 4.0),
    };
    let block = mixed_of(&[sound, sound], 4);
    assert_eq!(block.ears[0], [0.0, 0.5, 1.0, 1.5]);
    assert_eq!(block.ears[1], [4.0, 3.0, 2.0, 1.0]);
    assert_eq!(block.to_echo, [8.0; 4]);
}

#[test]
fn a_sound_cut_off_mid_file_falls_silent_within_four_milliseconds() {
    let cut = HeardByAnEar {
        sounds_until: 500.0,
        ..heard(300.0, 600.0, false)
    };
    let left = left_of(cut, 300);
    assert_eq!(left[8], 309.0);
    assert_eq!(left[104], 405.0 * 0.5);
    assert!(left[200..].iter().all(|sample| *sample == 0.0));
}

#[test]
fn a_sound_that_starts_mid_file_comes_in_gently_and_one_from_its_start_at_once() {
    let begins = HeardByAnEar {
        sounds_from: 100.0,
        ..heard(98.0, 102.0, false)
    };
    assert_eq!(left_of(begins, 4), [0.0, 0.0, 101.0, 102.0]);
    let gently = left_of(
        HeardByAnEar {
            starts_mid_file: true,
            ..begins
        },
        4,
    );
    assert_eq!(gently, [0.0, 0.0, 0.0, 102.0 * (1.0 / 192.0) as f32]);
}

#[test]
fn a_sound_past_what_is_held_or_at_no_place_at_all_is_not_read() {
    let held = a_climb();
    let past = HeardByAnEar {
        starts: [0, 1],
        ..heard(0.0, 1.0, false)
    };
    let sound = HeardSound {
        ears: [past; 2],
        echoed: Loudness::default(),
    };
    assert!(mixed(held.each_ref().map(Vec::as_slice), &[sound], 4).is_err());
    for nowhere in [f64::NAN, f64::INFINITY] {
        assert_eq!(left_of(heard(nowhere, 4.0, true), 4), [0.0; 4]);
        assert_eq!(left_of(heard(0.0, nowhere, false), 4), [0.0; 4]);
    }
}
