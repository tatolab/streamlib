// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A block of many sounds, each read from its file between samples as an ear hears it, added up.

use pyo3::buffer::ReadOnlyCell;

/// How many bands a sound is held in: below 500 Hz, up to 3.5 kHz, and above it.
pub const BANDS: usize = 3;

/// The bands at each rate they are held at, and how many times fewer samples hold them than the
/// highest: the two lower ones at half of it.
const HELD_AT: [(f64, &[usize]); 2] = [(2.0, &[0, 1]), (1.0, &[2])];

/// How many samples a sound cut off mid-file takes to fall silent: 4 ms at 48 kHz.
const CUT_SAMPLES: f64 = 192.0;

/// A sample as it is held: a number, or one in an array of Python's.
pub trait HeldSample {
    fn value(&self) -> f32;
}

impl HeldSample for i16 {
    fn value(&self) -> f32 {
        f32::from(*self)
    }
}

impl HeldSample for ReadOnlyCell<i16> {
    fn value(&self) -> f32 {
        f32::from(self.get())
    }
}

/// How many bits count a place between two samples, and how many of them a 32-bit float holds whole.
const SHARE_BITS: u32 = 32;
const SHARE_BITS_KEPT: u32 = 24;
const A_SAMPLE: f64 = (1_u64 << SHARE_BITS) as f64;
const A_SAMPLE_KEPT: f32 = (1_u32 << SHARE_BITS_KEPT) as f32;
const SHARE_KEPT: i32 = (1 << SHARE_BITS_KEPT) - 1;

/// How loud each band is at a block's start and at its end, which it goes evenly between.
#[derive(Clone, Copy, Debug, Default)]
pub struct Loudness {
    pub before: [f32; BANDS],
    pub after: [f32; BANDS],
}

impl Loudness {
    /// How loud each band is at the start, and then how loud each is at the end.
    pub fn at_both_ends(loudness: &[f32; 2 * BANDS]) -> Self {
        let [a, b, c, d, e, f] = *loudness;
        Self {
            before: [a, b, c],
            after: [d, e, f],
        }
    }
}

/// One sound as one ear hears it over a block.
#[derive(Clone, Copy, Debug)]
pub struct HeardByAnEar {
    /// Where its file's channel begins in the lower bands, and in the highest.
    pub starts: [usize; 2],
    /// How many samples long its file is in the highest band.
    pub length: usize,
    /// Whether it starts over past its end, where any other is silent.
    pub loops: bool,
    /// The sample of its file it is read from, and the one it is read towards.
    pub first: f64,
    pub last: f64,
    /// The samples of its file it sounds from and until, infinite for no such end.
    pub sounds_from: f64,
    pub sounds_until: f64,
    /// Whether it starts mid-file, where it has to come in gently.
    pub starts_mid_file: bool,
    pub loudness: Loudness,
}

/// One sound at both ears, and how much of what the left one hears goes to the echo.
#[derive(Clone, Copy, Debug)]
pub struct HeardSound {
    pub ears: [HeardByAnEar; 2],
    pub echoed: Loudness,
}

/// A block of sound: what the left and the right ear hear, and what goes to the echo.
#[derive(Debug, PartialEq)]
pub struct MixedBlock {
    pub ears: [Vec<f32>; 2],
    pub to_echo: Vec<f32>,
}

/// A sound reaches past the samples its bands hold.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("a sound of {length} samples at {start} is past the {held} a band holds")]
pub struct PastWhatIsHeld {
    start: usize,
    length: usize,
    held: usize,
}

/// Where a block reads one file at one rate: the sample before each place, and how far past it.
struct PlacesRead {
    before: Vec<Option<usize>>,
    /// The sample before the block's earliest, where the block stays within the file.
    within_from: Option<usize>,
    after_it: Vec<u32>,
    share: Vec<f32>,
}

impl PlacesRead {
    fn of_a_block_of(count: usize) -> Self {
        Self {
            before: vec![None; count],
            within_from: None,
            after_it: vec![0; count],
            share: vec![0.0; count],
        }
    }

    /// Lay out a block read from `first` towards `last` of a file `length` samples long.
    fn lay_out(&mut self, first: f64, last: f64, length: usize, loops: bool) {
        let long = last - first;
        let base = first.min(last).floor();
        // Counted in whole steps of a small share of a sample, which is quicker than in floats.
        let mut at = ((first - base) * A_SAMPLE) as i64;
        let by = (long / self.share.len() as f64 * A_SAMPLE) as i64;
        for (after_it, share) in self.after_it.iter_mut().zip(&mut self.share) {
            *after_it = (at >> SHARE_BITS) as u32;
            *share =
                ((at >> (SHARE_BITS - SHARE_BITS_KEPT)) as i32 & SHARE_KEPT) as f32 / A_SAMPLE_KEPT;
            at = at.wrapping_add(by);
        }
        let length = length as i64;
        let base = if loops {
            (base as i64).rem_euclid(length)
        } else {
            base as i64
        };
        // Finite, as what is not reads as no number at all.
        let within = long.is_finite()
            && base >= 0
            && base.saturating_add(long.abs().ceil() as i64) < length - 2;
        self.within_from = within.then_some(base as usize);
        if within {
            return;
        }
        for (before, after_it) in self.before.iter_mut().zip(&self.after_it) {
            let there = base.saturating_add(i64::from(*after_it));
            *before = if loops {
                Some(there.rem_euclid(length) as usize)
            } else {
                (0..length - 1).contains(&there).then_some(there as usize)
            };
        }
    }

    /// Read one band of `channel`, whose last sample is its first again, into `read`.
    fn read(&self, channel: &[impl HeldSample], read: &mut [f32]) {
        let between = |at: usize, share: f32| {
            let (here, next) = (channel[at].value(), channel[at + 1].value());
            here + (next - here) * share
        };
        if let Some(from) = self.within_from {
            for ((read, after_it), share) in read.iter_mut().zip(&self.after_it).zip(&self.share) {
                *read = between(from + *after_it as usize, *share);
            }
        } else {
            for ((read, before), share) in read.iter_mut().zip(&self.before).zip(&self.share) {
                *read = before.map_or(0.0, |at| between(at, *share));
            }
        }
    }
}

/// How much of each sample of `heard` is let through: none before its start and after its end, with
/// a short fade where its file goes on. `false` where all of it is.
fn lay_out_its_cut(heard: &HeardByAnEar, let_through: &mut [f32]) -> bool {
    let (first, last) = (heard.first, heard.last);
    if first.min(last) >= heard.sounds_from + CUT_SAMPLES
        && first.max(last) <= heard.sounds_until - CUT_SAMPLES
    {
        return false;
    }
    let count = let_through.len() as f64;
    for (at, let_through) in let_through.iter_mut().enumerate() {
        let sample = first + (last - first) * (at as f64 / count);
        let comes = if heard.starts_mid_file {
            ((sample - heard.sounds_from) / CUT_SAMPLES).clamp(0.0, 1.0)
        } else if sample >= heard.sounds_from {
            1.0
        } else {
            0.0
        };
        let goes = ((heard.sounds_until - sample) / CUT_SAMPLES).clamp(0.0, 1.0);
        *let_through = (comes * goes) as f32;
    }
    true
}

/// Add `read` to `sum`, going from as loud as `before` to as loud as `after`.
fn add(sum: &mut [f32], read: &[f32], ramp: &[f32], before: f32, after: f32) {
    let more = after - before;
    for ((sum, read), along) in sum.iter_mut().zip(read).zip(ramp) {
        *sum += read * (before + more * along);
    }
}

/// The next `count` samples of `sounds`, whose files' samples `bands` hold end to end, each channel
/// followed by its first sample again.
pub fn mixed(
    bands: [&[impl HeldSample]; BANDS],
    sounds: &[HeardSound],
    count: usize,
) -> Result<MixedBlock, PastWhatIsHeld> {
    let silent = || vec![0.0_f32; count];
    let mut block = MixedBlock {
        ears: [silent(), silent()],
        to_echo: silent(),
    };
    let ramp: Vec<f32> = (0..count)
        .map(|at| (at as f64 / count as f64) as f32)
        .collect();
    let (mut read, mut let_through) = (silent(), silent());
    let mut places = PlacesRead::of_a_block_of(count);
    for sound in sounds {
        for (ear, heard) in sound.ears.iter().enumerate() {
            let is_cut = lay_out_its_cut(heard, &mut let_through);
            for ((step, its_bands), start) in HELD_AT.iter().zip(heard.starts) {
                let length = heard.length / *step as usize;
                places.lay_out(
                    heard.first / step,
                    heard.last / step,
                    length.max(1),
                    heard.loops,
                );
                for &band in *its_bands {
                    let channel = (length > 0)
                        .then(|| bands[band].get(start..)?.get(..=length))
                        .flatten()
                        .ok_or(PastWhatIsHeld {
                            start,
                            length,
                            held: bands[band].len(),
                        })?;
                    places.read(channel, &mut read);
                    if is_cut {
                        for (read, share) in read.iter_mut().zip(&let_through) {
                            *read *= share;
                        }
                    }
                    let Loudness { before, after } = heard.loudness;
                    add(
                        &mut block.ears[ear],
                        &read,
                        &ramp,
                        before[band],
                        after[band],
                    );
                    if ear == 0 {
                        let Loudness { before, after } = sound.echoed;
                        add(&mut block.to_echo, &read, &ramp, before[band], after[band]);
                    }
                }
            }
        }
    }
    Ok(block)
}

#[cfg(test)]
mod tests {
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
        let nowhere = left_of(heard(f64::NAN, f64::INFINITY, true), 4);
        assert_eq!(nowhere.len(), 4);
    }
}
