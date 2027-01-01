// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use super::*;
use crate::audio_samples_awaiting_playback_ring::{
    AudioSamplesAwaitingPlaybackRing, FilledDevicePeriod,
};

const RATE: f64 = 48_000.0;
const BLOCK: usize = 480;
const SETTLES: f64 = 5.0;

/// How a device whose clock runs `device_faster_by` millionths faster than the graph's fared.
struct Fared {
    gaps: usize,
    most_waiting_seconds: f64,
}

/// Hours of playback through the ring itself in virtual time, one byte a sample, each block
/// coming up to 5 ms late as a node that looks every 5 ms sends it. What is counted comes after
/// `settles_in_seconds`.
fn after_hours_of(
    device_faster_by: f64,
    period: usize,
    hours: f64,
    settles_in_seconds: f64,
    follows: bool,
) -> Fared {
    let ring = AudioSamplesAwaitingPlaybackRing::with_byte_capacity(16 * BLOCK);
    let mut pace = PaceOfTheDevice::default();
    let device_period = period as f64 / RATE / (1.0 + device_faster_by * 1e-6);
    let (mut block_at, mut device_at, mut blocks, mut owed) = (0.0, 0.0137, 0_u64, 0.0);
    let mut taken = vec![0_u8; period];
    let mut dice = 1_u64;
    let mut fared = Fared {
        gaps: 0,
        most_waiting_seconds: 0.0,
    };
    while device_at < hours * 3_600.0 {
        if block_at <= device_at {
            let stretch = match ring.sound_waiting() {
                Some(waiting) if follows => pace.stretch_for(
                    waiting.byte_count as f64 / RATE,
                    waiting.device_period_byte_count as f64 / RATE,
                    BLOCK as f64 / RATE,
                ),
                _ => 0.0,
            };
            owed += BLOCK as f64 * (1.0 + stretch);
            let _ = ring.hand_off_for_playback(&vec![0; owed as usize], Duration::ZERO, || false);
            owed = owed.fract();
            blocks += 1;
            dice = dice
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let late = (dice >> 40) as f64 / f64::from(1 << 24) * 0.005;
            block_at = blocks as f64 * BLOCK as f64 / RATE + late;
        } else {
            if let FilledDevicePeriod::Playing {
                silent_byte_count,
                still_queued_byte_count,
            } = ring.fill_one_device_period(&mut taken)
                && device_at > settles_in_seconds
            {
                fared.gaps += usize::from(silent_byte_count > 0);
                fared.most_waiting_seconds = fared
                    .most_waiting_seconds
                    .max((still_queued_byte_count + period) as f64 / RATE);
            }
            device_at += device_period;
        }
    }
    fared
}

#[test]
fn a_device_on_another_clock_plays_for_hours_with_no_gap_and_no_growing_delay() {
    for device_faster_by in [-500.0, -50.0, 0.0, 50.0, 500.0] {
        for period in [128, 1024, 2048] {
            let fared = after_hours_of(device_faster_by, period, 1.0, SETTLES, true);
            let named = format!("{device_faster_by} millionths, periods of {period}");
            assert_eq!(fared.gaps, 0, "{named}");
            let most = period as f64 / RATE * 2.0 + 0.030;
            assert!(
                fared.most_waiting_seconds < most,
                "{named}: {} s waited",
                fared.most_waiting_seconds
            );
        }
    }
}

#[test]
fn a_device_left_to_its_own_clock_plays_gaps_or_falls_behind() {
    assert!(after_hours_of(50.0, 1024, 2.0, 0.0, false).gaps > 300);
    assert!(after_hours_of(-50.0, 1024, 2.0, 0.0, false).most_waiting_seconds > 0.14);
}

#[test]
fn a_stall_is_made_up_at_no_more_than_the_most_it_stretches() {
    let mut pace = PaceOfTheDevice::default();
    for waiting in [0.0, 5.0] {
        for _ in 0..1_000 {
            let stretch = pace.stretch_for(waiting, 0.021, 0.01);
            assert!(stretch.abs() <= MOST_STRETCH, "{stretch}");
        }
    }
}

#[test]
fn a_stretched_tone_stays_clean_in_both_channels_across_blocks() {
    for (hertz, most_wrong) in [(440.0, 1e-4), (5_000.0, 1e-4), (15_000.0, 1e-3)] {
        let stretch = 0.0003;
        let mut stretching = StretchedSound::of_channels(2);
        let mut out = Vec::new();
        for block in 0..50 {
            let samples: Vec<f32> = (0..BLOCK)
                .flat_map(|at| {
                    let turned = 2.0 * PI * hertz * (block * BLOCK + at) as f64 / RATE;
                    [turned.sin() as f32, turned.cos() as f32 * 0.5]
                })
                .collect();
            out.extend(stretching.stretched_by(stretch, &samples));
        }
        let long = out.len() / 2;
        assert!(
            (long as f64 - 24_000.0 * (1.0 + stretch)).abs() < TAPS as f64,
            "{long}"
        );
        // The first is heard from half a filter before the sound begins.
        let late = (TAPS / 2) as f64;
        let worst = (TAPS..long)
            .map(|at| {
                let turned = 2.0 * PI * hertz * (at as f64 / (1.0 + stretch) - late) / RATE;
                let left = (f64::from(out[at * 2]) - turned.sin()).abs();
                left.max((f64::from(out[at * 2 + 1]) - turned.cos() * 0.5).abs())
            })
            .fold(0.0, f64::max);
        assert!(worst < most_wrong, "{hertz} Hz is {worst} off");
    }
}
