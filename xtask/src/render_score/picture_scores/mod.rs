// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How far one captured still is from one reference: FLIP, SSIM and FLIP's error map, with the
//! presenter's card left out.
//!
//! FLIP is NVIDIA's reference implementation (BSD-3-Clause), run through the `nv-flip` crate in
//! its LDR mode on sRGB pictures at its default 67 pixels per degree, the setting the render
//! baseline was scored with through the `flip-evaluator` package. SSIM is Wang et al. 2004 on
//! BT.709 luma: an 11-tap Gaussian window of sigma 1.5, with K1 = 0.01 and K2 = 0.03.

use anyhow::Result;

use crate::rgba8_image::Rgba8Image;

/// The grey a pixel left out of the score is painted in the error map, so the map shows what
/// was not scored rather than a false zero.
const LEFT_OUT_GREY: u8 = 96;

/// SSIM's window: Gaussian, 11 taps, sigma 1.5.
const SSIM_WINDOW_RADIUS: usize = 5;
const SSIM_WINDOW_SIGMA: f64 = 1.5;

/// SSIM's stabilising constants, `(K × L)²` for an 8-bit range `L` of 255.
const SSIM_LUMINANCE_CONSTANT: f64 = (0.01 * 255.0) * (0.01 * 255.0);
const SSIM_CONTRAST_CONSTANT: f64 = (0.03 * 255.0) * (0.03 * 255.0);

/// Which pixels a score counts: all of them but the presenter's card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScoredPixels {
    pub pixel_width: u32,
    pub pixel_height: u32,
    counted: Vec<bool>,
}

impl ScoredPixels {
    pub fn every_pixel(pixel_width: u32, pixel_height: u32) -> Self {
        Self {
            pixel_width,
            pixel_height,
            counted: vec![true; (pixel_width as usize) * (pixel_height as usize)],
        }
    }

    /// Every pixel the presenter mask leaves black: the mask is white where the card shows.
    pub fn outside_the_presenter_mask(presenter_mask: &Rgba8Image) -> Self {
        Self {
            pixel_width: presenter_mask.pixel_width,
            pixel_height: presenter_mask.pixel_height,
            counted: presenter_mask
                .rgba_bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| pixel[0] < 128)
                .collect(),
        }
    }

    pub fn counts(&self, pixel_index: usize) -> bool {
        self.counted[pixel_index]
    }

    pub fn counted_pixel_count(&self) -> usize {
        self.counted.iter().filter(|counted| **counted).count()
    }

    /// The mean of `per_pixel` over the counted pixels.
    fn mean_of(&self, per_pixel: impl Iterator<Item = f64>) -> f64 {
        let (sum, count) = per_pixel
            .zip(&self.counted)
            .filter(|(_, counted)| **counted)
            .fold((0.0, 0usize), |(sum, count), (value, _)| {
                (sum + value, count + 1)
            });
        sum / count as f64
    }
}

/// One capture's scores against one reference.
#[derive(Debug, Clone)]
pub struct PictureScores {
    /// FLIP's mean error over the counted pixels, 0 for identical and 1 for the worst.
    pub flip: f64,
    /// SSIM's mean over the counted pixels, 1 for identical.
    pub structural_similarity: f64,
    /// FLIP's per-pixel error through the magma colour map, left-out pixels in grey.
    pub flip_error_map: Rgba8Image,
}

impl PictureScores {
    pub fn of(reference: &Rgba8Image, capture: &Rgba8Image, scored: &ScoredPixels) -> Result<Self> {
        let extent = (reference.pixel_width, reference.pixel_height);
        anyhow::ensure!(
            (capture.pixel_width, capture.pixel_height) == extent
                && (scored.pixel_width, scored.pixel_height) == extent,
            "the capture is {}x{} and the mask {}x{}, but the reference is {}x{}",
            capture.pixel_width,
            capture.pixel_height,
            scored.pixel_width,
            scored.pixel_height,
            extent.0,
            extent.1
        );
        anyhow::ensure!(
            scored.counted_pixel_count() > 0,
            "the mask leaves no pixel to score"
        );

        let flip_errors = nv_flip::flip(
            nv_flip::FlipImageRgb8::with_data(extent.0, extent.1, &rgb_bytes_of(reference)),
            nv_flip::FlipImageRgb8::with_data(extent.0, extent.1, &rgb_bytes_of(capture)),
            nv_flip::DEFAULT_PIXELS_PER_DEGREE,
        );
        let flip = scored.mean_of(flip_errors.to_vec().into_iter().map(f64::from));
        let flip_error_map = error_map_with_left_out_pixels_grey(&flip_errors, scored)?;

        let structural_similarity = scored.mean_of(
            structural_similarity_map(&bt709_luma_of(reference), &bt709_luma_of(capture), extent)
                .into_iter(),
        );

        Ok(Self {
            flip,
            structural_similarity,
            flip_error_map,
        })
    }
}

fn rgb_bytes_of(picture: &Rgba8Image) -> Vec<u8> {
    picture
        .rgba_bytes
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect()
}

/// BT.709 luma of each pixel's encoded sRGB values, on the 0–255 scale.
pub(crate) fn bt709_luma_of(picture: &Rgba8Image) -> Vec<f64> {
    picture
        .rgba_bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| {
            0.2126 * f64::from(pixel[0])
                + 0.7152 * f64::from(pixel[1])
                + 0.0722 * f64::from(pixel[2])
        })
        .collect()
}

fn error_map_with_left_out_pixels_grey(
    flip_errors: &nv_flip::FlipImageFloat,
    scored: &ScoredPixels,
) -> Result<Rgba8Image> {
    let coloured = flip_errors.apply_color_lut(&nv_flip::magma_lut()).to_vec();
    let rgba_bytes = coloured
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
        .flat_map(|(pixel_index, rgb)| {
            if scored.counts(pixel_index) {
                [rgb[0], rgb[1], rgb[2], 0xFF]
            } else {
                [LEFT_OUT_GREY, LEFT_OUT_GREY, LEFT_OUT_GREY, 0xFF]
            }
        })
        .collect();
    Rgba8Image::from_rgba_bytes(flip_errors.width(), flip_errors.height(), rgba_bytes)
}

/// SSIM at every pixel, its window clamped at the picture's edges.
fn structural_similarity_map(reference: &[f64], capture: &[f64], extent: (u32, u32)) -> Vec<f64> {
    let blurred = |plane: &[f64]| gaussian_blurred(plane, extent);
    let product = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).collect::<Vec<f64>>();

    let reference_mean = blurred(reference);
    let capture_mean = blurred(capture);
    let reference_square_mean = blurred(&product(reference, reference));
    let capture_square_mean = blurred(&product(capture, capture));
    let cross_mean = blurred(&product(reference, capture));

    (0..reference.len())
        .map(|index| {
            let (mean_x, mean_y) = (reference_mean[index], capture_mean[index]);
            let variance_x = reference_square_mean[index] - mean_x * mean_x;
            let variance_y = capture_square_mean[index] - mean_y * mean_y;
            let covariance = cross_mean[index] - mean_x * mean_y;
            ((2.0 * mean_x * mean_y + SSIM_LUMINANCE_CONSTANT)
                * (2.0 * covariance + SSIM_CONTRAST_CONSTANT))
                / ((mean_x * mean_x + mean_y * mean_y + SSIM_LUMINANCE_CONSTANT)
                    * (variance_x + variance_y + SSIM_CONTRAST_CONSTANT))
        })
        .collect()
}

/// `plane` through SSIM's normalised Gaussian window, rows then columns, clamping at the edges.
fn gaussian_blurred(plane: &[f64], (pixel_width, pixel_height): (u32, u32)) -> Vec<f64> {
    let (width, height) = (pixel_width as usize, pixel_height as usize);
    let taps: Vec<f64> = (0..=2 * SSIM_WINDOW_RADIUS)
        .map(|tap| {
            let offset = tap as f64 - SSIM_WINDOW_RADIUS as f64;
            (-(offset * offset) / (2.0 * SSIM_WINDOW_SIGMA * SSIM_WINDOW_SIGMA)).exp()
        })
        .collect();
    let tap_sum: f64 = taps.iter().sum();
    let weight = |tap: usize| taps[tap] / tap_sum;
    let clamped = |position: usize, tap: usize, length: usize| {
        (position + tap)
            .saturating_sub(SSIM_WINDOW_RADIUS)
            .min(length - 1)
    };

    let mut along_rows = vec![0.0; plane.len()];
    for row in 0..height {
        for column in 0..width {
            along_rows[row * width + column] = (0..taps.len())
                .map(|tap| weight(tap) * plane[row * width + clamped(column, tap, width)])
                .sum();
        }
    }
    let mut blurred = vec![0.0; plane.len()];
    for row in 0..height {
        for column in 0..width {
            blurred[row * width + column] = (0..taps.len())
                .map(|tap| weight(tap) * along_rows[clamped(row, tap, height) * width + column])
                .sum();
        }
    }
    blurred
}

#[cfg(test)]
mod tests;
