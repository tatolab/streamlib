// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Plays what the graph sends at the pace the device plays it: the sound is stretched or squeezed,
//! too little to hear, by what keeps a little of it queued at the lowest the queue gets.

use std::f64::consts::PI;

use tatolab_module_sdk::ModuleHostAudioStreamFormat;

use crate::audio_samples_awaiting_playback_ring::LeftAfterAPeriod;

/// The most a sound is stretched or squeezed: a thirtieth of a semitone, more than any two working
/// clocks differ by.
const MOST_STRETCH: f64 = 0.002;

/// How much should be left of the queue at its lowest, to begin with. The lowest already has in it
/// how late blocks come, how many come at once, and how much the device takes.
const LEFT_AT_THE_LOWEST_SECONDS: f64 = 0.005;

/// How much more should be left each time the device runs dry: blocks and periods that slip past
/// each other move the lowest by a whole one of them in a step.
const MORE_LEFT_ONCE_DRY_SECONDS: f64 = 0.005;
/// The most that should be left, however often it runs dry.
const MOST_LEFT_AT_THE_LOWEST_SECONDS: f64 = 0.035;

/// The lowest is the least of the last one to two of these.
const LOWEST_SEEN_OVER_SECONDS: f64 = 1.0;

/// How much of the queue's error is made up each second. Slow enough that the steps the lowest
/// moves in are not heard as a wobble.
const MADE_UP_EACH_SECOND: f64 = 0.05;

/// How quickly the lasting difference between the two clocks is learned, each second of error a
/// second: a quarter of the square of the above, where it settles without swinging.
const LEARNED_EACH_SECOND: f64 = MADE_UP_EACH_SECOND * MADE_UP_EACH_SECOND / 4.0;

/// The clocks' difference is learned only while the lowest is nearer than this to where it should
/// be: what is further off was left by a stall, not by a clock.
const MOST_ERROR_LEARNED_FROM_SECONDS: f64 = 0.02;

/// How much to stretch the sound, from the least of it the device's periods leave queued.
#[derive(Debug)]
pub(crate) struct PaceOfTheDevice {
    samples_a_second: f64,
    bytes_a_second: f64,
    /// The lowest the queue got in the stretch of time before this one, and in this one.
    lowest_seconds: [Option<f64>; 2],
    seconds_into_this_one: f64,
    should_be_left_seconds: f64,
    /// What the two clocks differ by, as learned so far.
    learned_stretch: f64,
}

impl PaceOfTheDevice {
    pub(crate) fn of(format: ModuleHostAudioStreamFormat) -> Self {
        let samples_a_second = f64::from(format.sample_rate) * f64::from(format.channels);
        Self {
            samples_a_second,
            bytes_a_second: samples_a_second * format.sample_format.bytes_per_sample() as f64,
            lowest_seconds: [None; 2],
            seconds_into_this_one: 0.0,
            should_be_left_seconds: LEFT_AT_THE_LOWEST_SECONDS,
            learned_stretch: 0.0,
        }
    }

    /// How many times as long the next block, of `interleaved_sample_count`, should last, less one,
    /// where `lowest_left` is the ring's own since the block before.
    pub(crate) fn stretch_for(
        &mut self,
        lowest_left: Option<LeftAfterAPeriod>,
        interleaved_sample_count: usize,
    ) -> f64 {
        let block_seconds = interleaved_sample_count as f64 / self.samples_a_second;
        self.seconds_into_this_one += block_seconds;
        if self.seconds_into_this_one >= LOWEST_SEEN_OVER_SECONDS {
            self.seconds_into_this_one = 0.0;
            self.lowest_seconds = [self.lowest_seconds[1], None];
        }
        if let Some(left) = lowest_left {
            // Half of what a full ring leaves, so that what should be left is always in reach.
            let most_should_be_left = (left.most_byte_count as f64 / self.bytes_a_second / 2.0)
                .min(MOST_LEFT_AT_THE_LOWEST_SECONDS);
            let left = left.byte_count as f64 / self.bytes_a_second;
            // Once for the many periods in a row that one stall leaves dry.
            if left < 0.0
                && self
                    .lowest_left_seconds()
                    .is_some_and(|lowest| lowest >= 0.0)
            {
                self.should_be_left_seconds += MORE_LEFT_ONCE_DRY_SECONDS;
            }
            self.should_be_left_seconds = self.should_be_left_seconds.min(most_should_be_left);
            self.lowest_seconds[1] =
                Some(self.lowest_seconds[1].map_or(left, |lowest| lowest.min(left)));
        }
        let Some(lowest) = self.lowest_left_seconds() else {
            return self.learned_stretch;
        };
        let error = self.should_be_left_seconds - lowest;
        if error.abs() < MOST_ERROR_LEARNED_FROM_SECONDS {
            self.learned_stretch = (self.learned_stretch
                + error * LEARNED_EACH_SECOND * block_seconds)
                .clamp(-MOST_STRETCH, MOST_STRETCH);
        }
        (error * MADE_UP_EACH_SECOND + self.learned_stretch).clamp(-MOST_STRETCH, MOST_STRETCH)
    }

    fn lowest_left_seconds(&self) -> Option<f64> {
        self.lowest_seconds.into_iter().flatten().reduce(f64::min)
    }
}

/// How many samples each stretched one is worked out from, half of them after it: a third of a
/// millisecond at 48 kHz, which is all the sound is late by.
const TAPS: usize = 32;
/// How many places between two samples the filter is worked out at; between those it goes straight.
const PLACES: usize = 256;
/// The middle of where the filter rolls off, as a share of the highest frequency the rate can hold.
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
