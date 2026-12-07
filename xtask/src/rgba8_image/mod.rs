// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One picture as tightly-packed 8-bit RGBA, read from and written to PNG: the
//! form both scorers start from, the codec proof's (`cargo xtask psnr`) and the
//! render benchmark's (`cargo xtask render-score`).

use std::borrow::Cow;
use std::path::Path;

use anyhow::{Context, Result};

/// One picture as tightly-packed 8-bit RGBA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba8Image {
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub rgba_bytes: Vec<u8>,
}

impl Rgba8Image {
    /// Build an image from bytes, refusing a buffer that does not hold exactly
    /// `pixel_width × pixel_height` RGBA pixels.
    pub fn from_rgba_bytes(
        pixel_width: u32,
        pixel_height: u32,
        rgba_bytes: Vec<u8>,
    ) -> Result<Self> {
        let expected_byte_len = (pixel_width as usize) * (pixel_height as usize) * 4;
        anyhow::ensure!(
            rgba_bytes.len() == expected_byte_len,
            "a {pixel_width}x{pixel_height} RGBA image is {expected_byte_len} bytes, got {}",
            rgba_bytes.len()
        );
        Ok(Self {
            pixel_width,
            pixel_height,
            rgba_bytes,
        })
    }

    /// Read a PNG as RGBA8.
    ///
    /// The reference set is mixed — palette, 1-bit and 16-bit greyscale,
    /// truecolour, because ImageMagick picks the narrowest encoding that fits
    /// each fixture — so every colour type normalises to 8 bits and then
    /// widens to RGBA. A scorer that read only truecolour PNGs would score the
    /// solid fixtures as unreadable rather than as passing.
    pub fn read_png(png_path: &Path) -> Result<Self> {
        let file = std::fs::File::open(png_path)
            .with_context(|| format!("opening {}", png_path.display()))?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder
            .read_info()
            .with_context(|| format!("{} is not a readable PNG", png_path.display()))?;

        let mut decoded = vec![0u8; reader.output_buffer_size()];
        let decoded_frame = reader
            .next_frame(&mut decoded)
            .with_context(|| format!("{} did not decode", png_path.display()))?;
        decoded.truncate(decoded_frame.buffer_size());

        let (pixel_width, pixel_height) = (decoded_frame.width, decoded_frame.height);
        let pixel_count = (pixel_width as usize) * (pixel_height as usize);
        let rgba_bytes = match decoded_frame.color_type {
            png::ColorType::Rgba => decoded,
            png::ColorType::Rgb => widen_to_rgba8(&decoded, pixel_count, |[red, green, blue]| {
                [red, green, blue, 0xFF]
            }),
            png::ColorType::Grayscale => {
                widen_to_rgba8(&decoded, pixel_count, |[luma]| [luma, luma, luma, 0xFF])
            }
            png::ColorType::GrayscaleAlpha => {
                widen_to_rgba8(&decoded, pixel_count, |[luma, alpha]| {
                    [luma, luma, luma, alpha]
                })
            }
            unexpected => anyhow::bail!(
                "{} normalised to {unexpected:?}, which this reader does not widen to RGBA",
                png_path.display()
            ),
        };
        Self::from_rgba_bytes(pixel_width, pixel_height, rgba_bytes)
    }

    /// Write the picture as an 8-bit RGBA PNG.
    pub fn write_png(&self, png_path: &Path) -> Result<()> {
        let file = std::fs::File::create(png_path)
            .with_context(|| format!("creating {}", png_path.display()))?;
        let mut encoder = png::Encoder::new(
            std::io::BufWriter::new(file),
            self.pixel_width,
            self.pixel_height,
        );
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&self.rgba_bytes))
            .with_context(|| format!("writing {}", png_path.display()))
    }

    /// The top-left `pixel_width × pixel_height` corner.
    ///
    /// This is the conformance crop a scorer owes an H.265 decode: a CTU-padded
    /// stream codes 1920x1088 for a 1920x1080 picture, and the padding rows
    /// carry content nobody encoded. Scoring them would measure the padding.
    pub fn cropped_to(&self, pixel_width: u32, pixel_height: u32) -> Result<Cow<'_, Self>> {
        anyhow::ensure!(
            pixel_width <= self.pixel_width && pixel_height <= self.pixel_height,
            "cannot crop a {}x{} image up to {pixel_width}x{pixel_height}",
            self.pixel_width,
            self.pixel_height
        );
        // The common path: only a CTU-padded decode arrives oversized, so an
        // owning crop here would copy every scored frame for nothing.
        if (pixel_width, pixel_height) == (self.pixel_width, self.pixel_height) {
            return Ok(Cow::Borrowed(self));
        }
        let source_row_byte_len = (self.pixel_width as usize) * 4;
        let cropped_row_byte_len = (pixel_width as usize) * 4;
        let mut rgba_bytes = Vec::with_capacity(cropped_row_byte_len * (pixel_height as usize));
        for row in 0..(pixel_height as usize) {
            let row_start = row * source_row_byte_len;
            rgba_bytes
                .extend_from_slice(&self.rgba_bytes[row_start..row_start + cropped_row_byte_len]);
        }
        Ok(Cow::Owned(Self::from_rgba_bytes(
            pixel_width,
            pixel_height,
            rgba_bytes,
        )?))
    }
}

/// Widen `SOURCE_BYTES_PER_PIXEL`-wide samples to RGBA8, one pixel at a time.
/// The source width is a const generic so a widening closure that reads more
/// channels than the caller declared is a compile error rather than an
/// out-of-bounds index.
fn widen_to_rgba8<const SOURCE_BYTES_PER_PIXEL: usize>(
    decoded: &[u8],
    pixel_count: usize,
    widen_one_pixel: impl Fn([u8; SOURCE_BYTES_PER_PIXEL]) -> [u8; 4],
) -> Vec<u8> {
    decoded
        .as_chunks::<SOURCE_BYTES_PER_PIXEL>()
        .0
        .iter()
        .take(pixel_count)
        .flat_map(|source| widen_one_pixel(*source))
        .collect()
}

#[cfg(test)]
mod tests;
