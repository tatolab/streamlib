// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a still frame cannot show: how much a capture flickers where the picture should hold
//! still under a moving camera, and how evenly its frames arrive.

use anyhow::Result;
use serde::Serialize;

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

/// How a run's frame times spread, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct FrameTimeSpread {
    pub frame_count: usize,
    pub median_ms: f64,
    pub ninety_ninth_percentile_ms: f64,
    pub worst_ms: f64,
}

impl FrameTimeSpread {
    /// The spread of `frame_times_ms`, its percentiles by nearest rank.
    pub fn of(frame_times_ms: &[f64]) -> Result<Self> {
        anyhow::ensure!(
            !frame_times_ms.is_empty(),
            "there are no frame times to spread"
        );
        anyhow::ensure!(
            frame_times_ms
                .iter()
                .all(|time| time.is_finite() && *time >= 0.0),
            "every frame time must be a finite, non-negative number of milliseconds"
        );
        let mut sorted = frame_times_ms.to_vec();
        sorted.sort_by(f64::total_cmp);
        let nearest_rank = |percentile: f64| {
            let rank = (percentile / 100.0 * sorted.len() as f64).ceil() as usize;
            sorted[rank.clamp(1, sorted.len()) - 1]
        };
        Ok(Self {
            frame_count: sorted.len(),
            median_ms: nearest_rank(50.0),
            ninety_ninth_percentile_ms: nearest_rank(99.0),
            worst_ms: sorted[sorted.len() - 1],
        })
    }
}

#[cfg(test)]
mod tests;
