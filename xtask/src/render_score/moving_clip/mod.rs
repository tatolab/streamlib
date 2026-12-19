// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a still frame cannot show: how much a capture flickers where the picture should hold
//! still under a moving camera, and how evenly its frames arrive.

use anyhow::{Context, Result};
use serde::Serialize;
use streamlib_runtime_client_contract::local_api_wire_contract::ProjectBeat;

use super::picture_scores::{ScoredPixels, bt709_luma_of};
use crate::rgba8_image::Rgba8Image;

/// The most a reference pixel's channel may change between two frames, in 8-bit steps, for the
/// pixel to count as still: one step, so dithering in the reference does not hide a region.
const STILL_REFERENCE_CHANGE_STEPS: u8 = 1;

/// How much the capture changes, frame to frame, where the reference holds still.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct StillRegionChange {
    /// The capture's mean absolute luma change over the still pixels, on the 0–1 scale.
    pub mean_luma_change: f64,
    /// The share of the scored pixels, over every frame pair, that counted as still.
    pub still_pixel_share: f64,
}

impl StillRegionChange {
    /// Measure across consecutive frame pairs of the two clips, which must have the same frame
    /// count and extent. A pair counts a pixel only where both its frames' `scored_per_frame`
    /// count it, so the presenter's card is left out wherever it stood in either frame.
    pub fn between(
        reference_frames: &[Rgba8Image],
        capture_frames: &[Rgba8Image],
        scored_per_frame: &[ScoredPixels],
    ) -> Result<Self> {
        anyhow::ensure!(
            reference_frames.len() == capture_frames.len()
                && reference_frames.len() == scored_per_frame.len(),
            "the capture clip has {} frames, the reference clip {} and its masks {}",
            capture_frames.len(),
            reference_frames.len(),
            scored_per_frame.len()
        );
        anyhow::ensure!(
            reference_frames.len() >= 2,
            "a clip needs two frames to change"
        );
        let extent = (
            reference_frames[0].pixel_width,
            reference_frames[0].pixel_height,
        );
        let extents = reference_frames
            .iter()
            .chain(capture_frames)
            .map(|frame| (frame.pixel_width, frame.pixel_height))
            .chain(
                scored_per_frame
                    .iter()
                    .map(|scored| (scored.pixel_width, scored.pixel_height)),
            );
        for frame_extent in extents {
            anyhow::ensure!(
                frame_extent == extent,
                "every clip frame and mask must be {}x{}, one is {}x{}",
                extent.0,
                extent.1,
                frame_extent.0,
                frame_extent.1
            );
        }

        let capture_luma: Vec<Vec<f64>> = capture_frames.iter().map(bt709_luma_of).collect();
        let (mut change_sum, mut still_count, mut scored_count) = (0.0, 0usize, 0usize);
        for pair in 1..reference_frames.len() {
            let (earlier, later) = (&reference_frames[pair - 1], &reference_frames[pair]);
            for (pixel_index, (earlier_pixel, later_pixel)) in earlier
                .rgba_bytes
                .as_chunks::<4>()
                .0
                .iter()
                .zip(later.rgba_bytes.as_chunks::<4>().0)
                .enumerate()
            {
                if !(scored_per_frame[pair - 1].counts(pixel_index)
                    && scored_per_frame[pair].counts(pixel_index))
                {
                    continue;
                }
                scored_count += 1;
                let reference_holds_still =
                    earlier_pixel[..3]
                        .iter()
                        .zip(&later_pixel[..3])
                        .all(|(earlier, later)| {
                            earlier.abs_diff(*later) <= STILL_REFERENCE_CHANGE_STEPS
                        });
                if reference_holds_still {
                    still_count += 1;
                    change_sum += (capture_luma[pair][pixel_index]
                        - capture_luma[pair - 1][pixel_index])
                        .abs();
                }
            }
        }
        anyhow::ensure!(
            still_count > 0,
            "the reference clip holds no pixel still, so there is no still region to measure"
        );
        Ok(Self {
            mean_luma_change: change_sum / still_count as f64 / 255.0,
            still_pixel_share: still_count as f64 / scored_count as f64,
        })
    }
}

/// The run of `reference_thumbnails.len()` consecutive capture frames that best matches the
/// reference clip: the start whose frames' mean squared luma difference from the reference's,
/// summed over the clip, is least. A live run plays the clip in a loop from wherever its capture
/// began, so this finds where one whole pass of it starts.
pub fn best_aligned_capture_start(
    reference_thumbnails: &[Vec<f64>],
    capture_thumbnails: &[Vec<f64>],
) -> Result<usize> {
    anyhow::ensure!(
        !reference_thumbnails.is_empty() && capture_thumbnails.len() >= reference_thumbnails.len(),
        "the capture has {} frames, fewer than the reference clip's {}",
        capture_thumbnails.len(),
        reference_thumbnails.len()
    );
    let thumbnail_length = reference_thumbnails[0].len();
    anyhow::ensure!(
        reference_thumbnails
            .iter()
            .chain(capture_thumbnails)
            .all(|thumbnail| thumbnail.len() == thumbnail_length),
        "every clip frame must have the same extent"
    );
    let difference = |start: usize| -> f64 {
        reference_thumbnails
            .iter()
            .zip(&capture_thumbnails[start..])
            .map(|(reference, capture)| {
                reference
                    .iter()
                    .zip(capture)
                    .map(|(reference, capture)| (reference - capture).powi(2))
                    .sum::<f64>()
            })
            .sum()
    };
    let starts = 0..=capture_thumbnails.len() - reference_thumbnails.len();
    Ok(starts
        .map(|start| (start, difference(start)))
        .min_by(|(_, earlier), (_, later)| earlier.total_cmp(later))
        .map(|(start, _)| start)
        .unwrap_or(0))
}

/// The mean BT.709 luma of each `shrink_factor`-square block of `frame`, on the 0–255 scale: a
/// frame small enough to compare many of, which still shows where the camera stood.
pub fn luma_thumbnail(frame: &Rgba8Image, shrink_factor: u32) -> Vec<f64> {
    let (width, height) = (frame.pixel_width as usize, frame.pixel_height as usize);
    let block = shrink_factor.max(1) as usize;
    let (columns, rows) = (width.div_ceil(block), height.div_ceil(block));
    let luma = bt709_luma_of(frame);
    let mut sums = vec![(0.0, 0u32); columns * rows];
    for (pixel_index, value) in luma.iter().enumerate() {
        let (x, y) = (pixel_index % width, pixel_index / width);
        let cell = &mut sums[(y / block) * columns + x / block];
        cell.0 += value;
        cell.1 += 1;
    }
    sums.into_iter()
        .map(|(sum, count)| sum / f64::from(count))
        .collect()
}

/// The period of `beat`, which Scene Render draws once on each tick of: no frame reaches the
/// screen sooner than this after the one before it.
pub fn period_ms_of(beat: ProjectBeat) -> f64 {
    1_000.0 * f64::from(beat.per_seconds()) / f64::from(beat.frames())
}

/// Read a beat written `<frames>/<per_seconds>`, such as `60/1` or `60000/1001`.
pub fn parse_a_beat(written: &str) -> Result<ProjectBeat> {
    let (frames, per_seconds) = written
        .split_once('/')
        .with_context(|| format!("a beat is written <frames>/<per_seconds>, not `{written}`"))?;
    ProjectBeat::new(frames.trim().parse()?, per_seconds.trim().parse()?).with_context(|| {
        format!("a beat ticks at least once in at least a second, not `{written}`")
    })
}

/// How a run's frame times spread, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct FrameTimeSpread {
    pub frame_count: usize,
    pub median_ms: f64,
    pub ninety_ninth_percentile_ms: f64,
    pub worst_ms: f64,
    /// The mean time between frames on screen, with the frames run in their order on the
    /// schedule of the beat their run was on: each starts on its tick, or at once when the frame
    /// before it ran past that tick, so a short frame after an overrun can be on screen for less
    /// than a tick.
    pub mean_on_screen_frame_ms: f64,
    /// The period of the beat the run was on.
    pub beat_period_ms: f64,
}

impl FrameTimeSpread {
    /// Frames a second on screen, from the mean time between them.
    pub fn on_screen_fps(&self) -> f64 {
        1000.0 / self.mean_on_screen_frame_ms
    }

    /// The spread of `frame_times_ms`, a run's on `beat`, its percentiles by nearest rank.
    pub fn of(frame_times_ms: &[f64], beat: ProjectBeat) -> Result<Self> {
        let percentiles = TimePercentiles::of(frame_times_ms)?;
        Ok(Self {
            frame_count: percentiles.count,
            median_ms: percentiles.median_ms,
            ninety_ninth_percentile_ms: percentiles.ninety_ninth_percentile_ms,
            worst_ms: percentiles.worst_ms,
            mean_on_screen_frame_ms: mean_on_screen_frame_ms_on_the_beat(frame_times_ms, beat),
            beat_period_ms: period_ms_of(beat),
        })
    }
}

/// The median, 99th percentile and worst of a series of times, in milliseconds, by nearest rank.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimePercentiles {
    pub count: usize,
    pub median_ms: f64,
    pub ninety_ninth_percentile_ms: f64,
    pub worst_ms: f64,
}

impl TimePercentiles {
    /// The percentiles of `times_ms`; refused for none, or for a time that is not a finite,
    /// non-negative number of milliseconds.
    pub fn of(times_ms: &[f64]) -> Result<Self> {
        anyhow::ensure!(!times_ms.is_empty(), "there are no frame times to spread");
        anyhow::ensure!(
            times_ms.iter().all(|time| time.is_finite() && *time >= 0.0),
            "every frame time must be a finite, non-negative number of milliseconds"
        );
        let mut sorted = times_ms.to_vec();
        sorted.sort_by(f64::total_cmp);
        let nearest_rank = |percentile: f64| {
            let rank = (percentile / 100.0 * sorted.len() as f64).ceil() as usize;
            sorted[rank.clamp(1, sorted.len()) - 1]
        };
        Ok(Self {
            count: sorted.len(),
            median_ms: nearest_rank(50.0),
            ninety_ninth_percentile_ms: nearest_rank(99.0),
            worst_ms: sorted[sorted.len() - 1],
        })
    }
}

/// The mean time between the starts of `frame_times_ms`, run in order on `beat` as the engine
/// schedules a node that follows it (`ProjectBeat::tick_after`).
fn mean_on_screen_frame_ms_on_the_beat(frame_times_ms: &[f64], beat: ProjectBeat) -> f64 {
    const NANOSECONDS_PER_MILLISECOND: f64 = 1_000_000.0;
    let mut tick = beat.tick_at(0);
    let mut start_ns = 0_i64;
    for time_ms in frame_times_ms {
        let end_ns = start_ns + (time_ms * NANOSECONDS_PER_MILLISECOND).round() as i64;
        tick = beat.tick_after(tick, end_ns).0;
        start_ns = end_ns.max(tick.pace_ns);
    }
    start_ns as f64 / NANOSECONDS_PER_MILLISECOND / frame_times_ms.len() as f64
}

#[cfg(test)]
mod tests;
