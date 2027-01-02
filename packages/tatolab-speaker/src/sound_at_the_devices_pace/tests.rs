// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::VecDeque;

use tatolab_module_sdk::ModuleHostAudioSampleFormat;

use super::*;
use crate::audio_samples_awaiting_playback_ring::{
    AudioSamplesAwaitingPlaybackRing, FilledDevicePeriod, LeftAfterAPeriod,
};

const RATE: f64 = 48_000.0;
/// The samples of each window the speaker's port hands on.
const BLOCK: usize = 480;
/// How many windows the port and its link hold before the oldest is lost.
const WINDOWS_THE_PORT_HOLDS: usize = 148;
/// What it takes to start, and for blocks and periods to slip past each other once.
const STARTS: f64 = 5.0;
const SETTLES: f64 = 1_200.0;
/// The format the runs are in, one channel of two bytes, small enough to run hours of.
const PLAYED: ModuleHostAudioStreamFormat = ModuleHostAudioStreamFormat {
    sample_rate: 48_000,
    channels: 1,
    sample_format: ModuleHostAudioSampleFormat::I16,
};

#[derive(Clone, Copy, Debug)]
struct Run {
    /// How many millionths faster than the graph's the device's clock runs.
    device_faster_by: f64,
    period: usize,
    /// How many samples the source sends at once.
    sent_at_once: usize,
    /// The source sends up to this late.
    late_by_seconds: f64,
    hours: f64,
    ring_holds: usize,
    /// How many seconds apart the source stops for one.
    stops_each_seconds: f64,
    follows: bool,
}

#[derive(Debug, Default)]
struct Fared {
    gaps_while_settling: usize,
    gaps: usize,
    most_waiting_seconds: f64,
    windows_lost: usize,
}

/// A run of playback in virtual time, through the ring and a port's queue ahead of it.
fn played(run: Run) -> Fared {
    let ring = AudioSamplesAwaitingPlaybackRing::with_byte_capacity(run.ring_holds * 2);
    let mut pace = PaceOfTheDevice::of(PLAYED);
    let device_period = run.period as f64 / RATE / (1.0 + run.device_faster_by * 1e-6);
    let mut stopped = 0.0;
    let mut stops_at = run.stops_each_seconds;
    let (mut sent_at, mut device_at, mut sent, mut owed) = (0.0, 0.0137, 0_u64, 0.0);
    let mut taken = vec![0_u8; run.period * 2];
    let silence = vec![0_u8; BLOCK * 4];
    let (mut unframed, mut queued) = (0, 0_usize);
    let mut port: VecDeque<()> = VecDeque::new();
    let mut handing_on = 0_usize;
    let mut dice = 1_u64;
    let mut fared = Fared::default();
    while device_at < run.hours * 3_600.0 {
        if sent_at <= device_at {
            unframed += run.sent_at_once;
            while unframed >= BLOCK {
                unframed -= BLOCK;
                port.push_back(());
                if port.len() > WINDOWS_THE_PORT_HOLDS {
                    port.pop_front();
                    fared.windows_lost += 1;
                }
            }
            sent += 1;
            dice = dice
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let late = (dice >> 40) as f64 / f64::from(1 << 24) * run.late_by_seconds;
            sent_at = sent as f64 * run.sent_at_once as f64 / RATE + stopped + late;
            if sent_at >= stops_at {
                stopped += 1.0;
                sent_at += 1.0;
                stops_at += run.stops_each_seconds;
            }
        } else {
            if let FilledDevicePeriod::Playing {
                silent_byte_count,
                still_queued_byte_count,
            } = ring.fill_one_device_period(&mut taken)
            {
                queued = still_queued_byte_count;
                let gap = usize::from(silent_byte_count > 0);
                if device_at <= SETTLES {
                    fared.gaps_while_settling += gap * usize::from(device_at > STARTS);
                } else {
                    fared.gaps += gap;
                    let waiting = (queued + handing_on) / 2 + port.len() * BLOCK + run.period;
                    fared.most_waiting_seconds =
                        fared.most_waiting_seconds.max(waiting as f64 / RATE);
                }
            }
            device_at += device_period;
        }
        // What the drain thread does: one window at a time, waiting for room in the ring.
        loop {
            let now = handing_on.min(run.ring_holds * 2 - queued);
            let _ =
                ring.hand_off_for_playback(&silence[..now], std::time::Duration::ZERO, || false);
            queued += now;
            handing_on -= now;
            if handing_on > 0 || port.pop_front().is_none() {
                break;
            }
            let lowest = ring.take_lowest_left();
            let stretch = if run.follows {
                pace.stretch_for(lowest, BLOCK)
            } else {
                0.0
            };
            owed += BLOCK as f64 * (1.0 + stretch);
            handing_on = owed as usize * 2;
            owed = owed.fract();
        }
    }
    fared
}

const AN_HOUR: Run = Run {
    device_faster_by: 0.0,
    period: 1024,
    sent_at_once: 480,
    late_by_seconds: 0.005,
    hours: 1.0,
    ring_holds: 16 * BLOCK,
    stops_each_seconds: f64::INFINITY,
    follows: true,
};

fn assert_steady(run: Run) {
    let fared = played(run);
    // A period, a send and how late it may come, each at once, and what is left at the lowest.
    let most = (run.period + run.sent_at_once + BLOCK) as f64 / RATE + run.late_by_seconds + 0.040;
    assert!(
        fared.gaps == 0
            && fared.gaps_while_settling <= 20
            && fared.windows_lost == 0
            && fared.most_waiting_seconds < most,
        "{run:?}: {fared:?}, and at most {most} s should wait"
    );
}

#[test]
fn a_device_on_another_clock_plays_for_hours_with_no_gap_and_no_growing_delay() {
    for device_faster_by in [-500.0, -50.0, 0.0, 50.0, 500.0] {
        for period in [128, 1024, 2048] {
            assert_steady(Run {
                device_faster_by,
                period,
                ..AN_HOUR
            });
        }
    }
}

#[test]
fn a_source_that_sends_much_at_once_plays_with_no_gap() {
    for (sent_at_once, period) in [
        (1024, 128),
        (1024, 512),
        (2048, 480),
        (2880, 1024),
        (4096, 1024),
    ] {
        for device_faster_by in [0.0, 50.0] {
            assert_steady(Run {
                device_faster_by,
                period,
                sent_at_once,
                ..AN_HOUR
            });
        }
    }
}

#[test]
fn a_device_that_takes_half_the_ring_at_once_loses_nothing() {
    for device_faster_by in [-50.0, 0.0, 50.0] {
        assert_steady(Run {
            device_faster_by,
            period: 4096,
            ..AN_HOUR
        });
    }
}

#[test]
fn a_source_that_stops_often_is_not_played_later_and_later_from_a_small_ring() {
    let fared = played(Run {
        period: 64,
        ring_holds: 1024,
        stops_each_seconds: 60.0,
        ..AN_HOUR
    });
    assert!(
        fared.windows_lost == 0 && fared.most_waiting_seconds < 0.040,
        "{fared:?}"
    );
}

fn left_of(byte_count: i64) -> Option<LeftAfterAPeriod> {
    Some(LeftAfterAPeriod {
        byte_count,
        most_byte_count: 100_000,
    })
}

#[test]
fn a_device_left_to_its_own_clock_plays_gaps_or_falls_behind() {
    let left = Run {
        hours: 2.0,
        follows: false,
        ..AN_HOUR
    };
    let faster = played(Run {
        device_faster_by: 50.0,
        ..left
    });
    assert!(faster.gaps > 300, "{faster:?}");
    let slower = played(Run {
        device_faster_by: -50.0,
        ..left
    });
    assert!(slower.most_waiting_seconds > 0.3, "{slower:?}");
}

#[test]
fn the_lowest_left_is_read_in_the_streams_own_format() {
    let stereo_f32 = ModuleHostAudioStreamFormat {
        sample_rate: 48_000,
        channels: 2,
        sample_format: ModuleHostAudioSampleFormat::F32,
    };
    // 15 ms left is 10 more than should be: 48 samples a millisecond, each of two channels of four bytes.
    let stretch = PaceOfTheDevice::of(stereo_f32).stretch_for(left_of(15 * 48 * 8), BLOCK * 2);
    assert!(
        (stretch + 0.010 * MADE_UP_EACH_SECOND).abs() < 1e-6,
        "{stretch}"
    );
}

#[test]
fn a_stall_is_made_up_at_the_most_it_stretches_and_teaches_nothing_of_the_clock() {
    for (left_seconds, most) in [(-1.0, MOST_STRETCH), (1.0, -MOST_STRETCH)] {
        let mut pace = PaceOfTheDevice::of(PLAYED);
        for _ in 0..1_000 {
            let left = (left_seconds * RATE * 2.0) as i64;
            assert_eq!(pace.stretch_for(left_of(left), BLOCK), most);
        }
        assert_eq!(pace.learned_stretch, 0.0);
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
