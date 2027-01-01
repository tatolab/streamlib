// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Plays what the graph sends at the pace the device plays it.
//!
//! A device counts its 48,000 samples a second by its own crystal, and the graph counts them by
//! another clock. Two such clocks differ by up to about a hundred millionths, a third of a second
//! an hour. Left alone, a faster device uses up the queue and then plays a gap every few seconds
//! for good, and a slower one lets the sound fall further and further behind the picture. So the
//! sound is stretched or squeezed by what keeps the queue as long as it should be, which is far
//! too little to hear.

use std::f64::consts::PI;

/// The most a sound is stretched or squeezed: a thirtieth of a semitone, more than any two working
/// clocks differ by.
const MOST_STRETCH: f64 = 0.002;

/// How much of the queue's error is made up each second. Slow enough that the steps the queue moves
/// in, a block in and a period out, are not heard as a wobble.
const MADE_UP_EACH_SECOND: f64 = 0.05;

/// How quickly the lasting difference between the two clocks is learned, each second of error a
/// second: a quarter of the square of the above, where it settles without swinging.
const LEARNED_EACH_SECOND: f64 = MADE_UP_EACH_SECOND * MADE_UP_EACH_SECOND / 4.0;

/// How long the queue's length is averaged over.
const AVERAGED_OVER_SECONDS: f64 = 2.0;

/// The clocks' difference is learned only while the queue is nearer than this to its length: what
/// is further off was left by a stall, not by a clock.
const MOST_ERROR_LEARNED_FROM_SECONDS: f64 = 0.02;

/// How much to stretch the sound, from how much of it waits.
#[derive(Debug, Default)]
pub(crate) struct PaceOfTheDevice {
    averaged_error_seconds: Option<f64>,
    /// What the two clocks differ by, as learned so far.
    learned_stretch: f64,
}

impl PaceOfTheDevice {
    /// How many times as long the next `block_seconds` of sound should last, less one, while
    /// `waiting_seconds` of it wait for a device that takes `period_seconds` at once.
    pub(crate) fn stretch_for(
        &mut self,
        waiting_seconds: f64,
        period_seconds: f64,
        block_seconds: f64,
    ) -> f64 {
        let error = seconds_that_should_wait(period_seconds, block_seconds) - waiting_seconds;
        let share = (block_seconds / AVERAGED_OVER_SECONDS).min(1.0);
        let averaged = self
            .averaged_error_seconds
            .map_or(error, |averaged| averaged + (error - averaged) * share);
        self.averaged_error_seconds = Some(averaged);
        if averaged.abs() < MOST_ERROR_LEARNED_FROM_SECONDS {
            self.learned_stretch = (self.learned_stretch
                + averaged * LEARNED_EACH_SECOND * block_seconds)
                .clamp(-MOST_STRETCH, MOST_STRETCH);
        }
        (averaged * MADE_UP_EACH_SECOND + self.learned_stretch).clamp(-MOST_STRETCH, MOST_STRETCH)
    }
}

/// How much sound should wait as a block arrives: what two periods queued before playback begins
/// average to, and never less than the period and the block that may fall due together.
fn seconds_that_should_wait(period_seconds: f64, block_seconds: f64) -> f64 {
    (period_seconds * 1.5).max(period_seconds + block_seconds)
}

/// How many samples each stretched one is worked out from, half of them after it: a third of a
/// millisecond at 48 kHz, which is all the sound is late by.
const TAPS: usize = 32;
/// How many places between two samples the filter is worked out at; between those it goes straight.
const PLACES: usize = 256;
/// The highest frequency kept whole, as a share of the highest the rate can hold.
const KEPT_BELOW: f64 = 0.93;

/// A sound stretched by a little at a time, without a step between blocks.
pub(crate) struct StretchedSound {
    channels: usize,
    filters: Vec<[f32; TAPS]>,
    /// The interleaved samples still needed, oldest first.
    heard: Vec<f32>,
    /// Where the next sample falls, in samples from the first of `heard`.
    next_at: f64,
}

impl StretchedSound {
    pub(crate) fn of_channels(channels: usize) -> Self {
        let channels = channels.max(1);
        Self {
            channels,
            filters: filters_between_samples(),
            heard: vec![0.0; (TAPS - 1) * channels],
            next_at: 0.0,
        }
    }

    /// `block` lasting `1.0 + stretch` times as long, interleaved as it came.
    pub(crate) fn stretched_by(&mut self, stretch: f64, block: &[f32]) -> Vec<f32> {
        self.heard.extend_from_slice(block);
        let held = self.heard.len() / self.channels;
        let step = 1.0 / (1.0 + stretch);
        let mut stretched = Vec::with_capacity(block.len() + block.len() / 100 + self.channels * 2);
        while self.next_at as usize + TAPS <= held {
            let first = self.next_at as usize;
            let place = (self.next_at - first as f64) * PLACES as f64;
            let before = place as usize;
            let share = (place - before as f64) as f32;
            let (from, to) = (&self.filters[before], &self.filters[before + 1]);
            for channel in 0..self.channels {
                let sample = self.heard[first * self.channels + channel..]
                    .iter()
                    .step_by(self.channels)
                    .zip(from.iter().zip(to))
                    .map(|(heard, (from, to))| heard * (from + (to - from) * share))
                    .sum();
                stretched.push(sample);
            }
            self.next_at += step;
        }
        let done_with = (self.next_at as usize).min(held);
        self.heard.drain(..done_with * self.channels);
        self.next_at -= done_with as f64;
        stretched
    }
}

/// The filter at each of `PLACES` places between two samples, and at the next sample.
fn filters_between_samples() -> Vec<[f32; TAPS]> {
    (0..=PLACES)
        .map(|place| {
            let middle = (TAPS / 2 - 1) as f64 + place as f64 / PLACES as f64;
            let taps: [f64; TAPS] = std::array::from_fn(|tap| {
                let away = tap as f64 - middle;
                let turned = PI * away * KEPT_BELOW;
                let wave = if away.abs() < 1e-9 {
                    1.0
                } else {
                    turned.sin() / turned
                };
                // A Blackman-Harris window over the filter's length.
                let across = (away / (TAPS / 2) as f64).clamp(-1.0, 1.0) * PI;
                let window = 0.35875
                    + 0.48829 * across.cos()
                    + 0.14128 * (2.0 * across).cos()
                    + 0.01168 * (3.0 * across).cos();
                wave * window
            });
            let whole: f64 = taps.iter().sum();
            taps.map(|tap| (tap / whole) as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests;
