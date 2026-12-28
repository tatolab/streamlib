// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project's picture drawn in the format a program chose: scaled to fit whole and centered on
//! black. Also the still card the camera shows while no project sends.
//!
//! No arithmetic here panics or leaves its slices whatever the sizes are, as it runs inside other
//! people's programs.

use crate::camera_format::{CameraFormat, PixelLayout};
use crate::shared_picture_memory::{YuyvPicture, picture_words};

/// One color of a limited-range BT.601 picture, which programs take a camera's YUV to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct YuvColor {
    y: u8,
    u: u8,
    v: u8,
}

impl YuvColor {
    fn macropixel(self) -> u32 {
        u32::from_le_bytes([self.y, self.u, self.y, self.v])
    }
}

const BLACK: YuvColor = YuvColor {
    y: 16,
    u: 128,
    v: 128,
};
/// `#0d1a4a`.
const CARD_BACKGROUND: YuvColor = YuvColor {
    y: 40,
    u: 151,
    v: 119,
};
/// `#2a5bff`.
const MARK_BLUE: YuvColor = YuvColor {
    y: 98,
    u: 207,
    v: 95,
};
const MARK_WHITE: YuvColor = YuvColor {
    y: 235,
    u: 128,
    v: 128,
};

/// Where between two source samples a drawn one falls: `weight_of_next` is in 256ths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SourcePosition {
    index: usize,
    next: usize,
    weight_of_next: u32,
}

/// Where each of `drawn` samples falls among `source` samples, centers matched to centers.
fn source_positions(source: u32, drawn: u32) -> Vec<SourcePosition> {
    let last = u64::from(source.saturating_sub(1));
    (0..u64::from(drawn))
        .map(|index| {
            let position = ((2 * index + 1) * u64::from(source) * 128 / u64::from(drawn))
                .saturating_sub(128)
                .min(last * 256);
            SourcePosition {
                index: (position / 256) as usize,
                next: (position / 256 + 1).min(last) as usize,
                weight_of_next: (position % 256) as u32,
            }
        })
        .collect()
}

/// The part of the drawn picture the source fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FilledRectangle {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

/// The largest centered rectangle of the source's shape, on even pixels so chroma lines up.
fn rectangle_the_source_fills(source: (u32, u32), drawn: (u32, u32)) -> FilledRectangle {
    let (source_width, source_height) = (u64::from(source.0.max(1)), u64::from(source.1.max(1)));
    let (drawn_width, drawn_height) = (u64::from(drawn.0), u64::from(drawn.1));
    let (width, height) = if drawn_width * source_height <= drawn_height * source_width {
        (drawn_width, drawn_width * source_height / source_width)
    } else {
        (drawn_height * source_width / source_height, drawn_height)
    };
    let even = |length: u64, limit: u32| (length as u32 / 2 * 2).max(2).min(limit);
    let (width, height) = (even(width, drawn.0), even(height, drawn.1));
    FilledRectangle {
        x: (drawn.0 - width) / 4 * 2,
        y: (drawn.1 - height) / 4 * 2,
        width,
        height,
    }
}

/// The two source rows a drawn one falls between: `weight_of_lower` is in 256ths.
struct RowsToBlend<'source> {
    upper: &'source [u32],
    lower: &'source [u32],
    weight_of_lower: u32,
}

impl RowsToBlend<'_> {
    /// The sample at `column`, where `sample` reads one source sample of a row.
    fn sample_at(&self, column: &SourcePosition, sample: impl Fn(&[u32], usize) -> u32) -> u8 {
        let between =
            |first: u32, second: u32, weight: u32| first * (256 - weight) + second * weight;
        let along = |samples: &[u32]| {
            between(
                sample(samples, column.index),
                sample(samples, column.next),
                column.weight_of_next,
            )
        };
        // The sum keeps 16 fraction bits.
        let sum = between(along(self.upper), along(self.lower), self.weight_of_lower);
        ((sum + 32768) >> 16) as u8
    }
}

/// How pictures of one size are drawn in one format, worked out once and kept.
#[derive(Debug)]
struct Drawing {
    source_size: (u32, u32),
    format: CameraFormat,
    filled: FilledRectangle,
    luma_columns: Vec<SourcePosition>,
    chroma_columns: Vec<SourcePosition>,
    rows: Vec<SourcePosition>,
}

impl Drawing {
    fn of(source_size: (u32, u32), format: CameraFormat) -> Self {
        let filled = rectangle_the_source_fills(source_size, (format.width, format.height));
        Self {
            source_size,
            format,
            filled,
            luma_columns: source_positions(source_size.0, filled.width),
            chroma_columns: source_positions(source_size.0 / 2, filled.width / 2),
            rows: source_positions(source_size.1, filled.height),
        }
    }

    fn leaves_the_source_as_it_is(&self) -> bool {
        self.source_size == (self.format.width, self.format.height)
    }

    /// Row `drawn_row` of the drawn picture, as macropixels.
    fn draw_row(&self, source: &YuyvPicture, drawn_row: u32, macropixels: &mut [u32]) {
        let source_row = |row: usize| {
            let macropixels_a_row = source.width as usize / 2;
            &source.macropixels[row * macropixels_a_row..(row + 1) * macropixels_a_row]
        };
        if self.leaves_the_source_as_it_is() {
            macropixels.copy_from_slice(source_row(drawn_row as usize));
            return;
        }
        macropixels.fill(BLACK.macropixel());
        let Some(row) = drawn_row
            .checked_sub(self.filled.y)
            .and_then(|row| self.rows.get(row as usize))
        else {
            return;
        };
        let between = RowsToBlend {
            upper: source_row(row.index),
            lower: source_row(row.next),
            weight_of_lower: row.weight_of_next,
        };
        let luma = |samples: &[u32], x: usize| (samples[x / 2] >> (x % 2 * 16)) & 0xff;
        let u = |samples: &[u32], x: usize| (samples[x] >> 8) & 0xff;
        let v = |samples: &[u32], x: usize| samples[x] >> 24;
        let filled_from = self.filled.x as usize / 2;
        for ((macropixel, chroma_column), luma_columns) in macropixels[filled_from..]
            .iter_mut()
            .zip(&self.chroma_columns)
            .zip(self.luma_columns.as_chunks::<2>().0)
        {
            *macropixel = u32::from_le_bytes([
                between.sample_at(&luma_columns[0], luma),
                between.sample_at(chroma_column, u),
                between.sample_at(&luma_columns[1], luma),
                between.sample_at(chroma_column, v),
            ]);
        }
    }
}

/// Draws pictures of any size in the format a program chose.
#[derive(Debug, Default)]
pub struct CameraPictureDrawer {
    drawing: Option<Drawing>,
    /// Two rows of macropixels, the rows one row of NV12 chroma is the mean of.
    row_pair: Vec<u32>,
}

impl CameraPictureDrawer {
    /// Draw `source` in `format` into the first [`CameraFormat::picture_bytes`] of `drawn`; `false`
    /// where `drawn` is shorter or `source` no whole picture, with nothing drawn.
    pub fn draw(&mut self, source: &YuyvPicture, format: CameraFormat, drawn: &mut [u8]) -> bool {
        let Some(drawn) = drawn.get_mut(..format.picture_bytes()) else {
            return false;
        };
        let (width, height) = (format.width as usize, format.height as usize);
        if picture_words(source.width, source.height) != Some(source.macropixels.len())
            || width == 0
            || height == 0
            || !width.is_multiple_of(4)
            || !height.is_multiple_of(2)
        {
            return false;
        }
        let source_size = (source.width, source.height);
        if self
            .drawing
            .as_ref()
            .is_none_or(|kept| kept.source_size != source_size || kept.format != format)
        {
            self.drawing = None;
        }
        let drawing = self
            .drawing
            .get_or_insert_with(|| Drawing::of(source_size, format));

        let macropixels_a_row = width / 2;
        self.row_pair.resize(width, 0);
        let (upper, lower) = self.row_pair.split_at_mut(macropixels_a_row);
        match format.pixel_layout {
            PixelLayout::Yuy2 => {
                for (row, drawn_row) in drawn.chunks_exact_mut(width * 2).enumerate() {
                    drawing.draw_row(source, row as u32, upper);
                    for (bytes, macropixel) in
                        drawn_row.as_chunks_mut::<4>().0.iter_mut().zip(&*upper)
                    {
                        *bytes = macropixel.to_le_bytes();
                    }
                }
            }
            PixelLayout::Nv12 => {
                let (luma, chroma) = drawn.split_at_mut(width * height);
                for (pair, (luma_rows, chroma_row)) in luma
                    .chunks_exact_mut(width * 2)
                    .zip(chroma.chunks_exact_mut(width))
                    .enumerate()
                {
                    drawing.draw_row(source, pair as u32 * 2, upper);
                    drawing.draw_row(source, pair as u32 * 2 + 1, lower);
                    let (upper_luma, lower_luma) = luma_rows.split_at_mut(width);
                    for (luma_row, macropixels) in [(upper_luma, &*upper), (lower_luma, &*lower)] {
                        for (bytes, macropixel) in
                            luma_row.as_chunks_mut::<2>().0.iter_mut().zip(macropixels)
                        {
                            let [y0, _, y1, _] = macropixel.to_le_bytes();
                            *bytes = [y0, y1];
                        }
                    }
                    for ((bytes, first), second) in chroma_row
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .zip(&*upper)
                        .zip(&*lower)
                    {
                        let [_, u0, _, v0] = first.to_le_bytes();
                        let [_, u1, _, v1] = second.to_le_bytes();
                        *bytes = [u0.midpoint(u1), v0.midpoint(v1)];
                    }
                }
            }
        }
        true
    }
}

/// The card the camera shows while no project sends: Tato's mark on dark blue. `None` for a size no
/// picture has, or where there is no memory for it.
pub fn still_card(width: u32, height: u32) -> Option<YuyvPicture> {
    let words = picture_words(width, height)?;
    let mut macropixels = Vec::new();
    macropixels.try_reserve_exact(words).ok()?;
    macropixels.extend((0..words).map(|index| {
        let x = (index % (width as usize / 2)) as i64 * 2;
        let y = (index / (width as usize / 2)) as i64;
        card_color_at(x, y, i64::from(width), i64::from(height)).macropixel()
    }));
    Some(YuyvPicture {
        width,
        height,
        macropixels,
    })
}

/// The mark is drawn on a 64 by 64 grid, a third of the card's shorter side across.
fn card_color_at(x: i64, y: i64, width: i64, height: i64) -> YuvColor {
    const GRID: i64 = 64;
    /// Grid coordinates are carried in hundredths.
    const FINE: i64 = 100;
    let mark_side = (width.min(height) / 3).max(1);
    let on_the_grid = |at: i64, length: i64| {
        (2 * at + 1 - length) * GRID * FINE / (2 * mark_side) + GRID * FINE / 2
    };
    let (x, y) = (on_the_grid(x, width), on_the_grid(y, height));
    // Whether the point is within `radius` of the line from `from` to `to`, an upright or level one.
    let is_within = |radius: i64, from: (i64, i64), to: (i64, i64)| {
        let from_x = x - x.clamp(from.0 * FINE, to.0 * FINE);
        let from_y = y - y.clamp(from.1 * FINE, to.1 * FINE);
        from_x * from_x + from_y * from_y <= radius * radius
    };
    let stroke_radius = 7 * FINE / 2;
    if is_within(stroke_radius, (19, 22), (45, 22)) || is_within(stroke_radius, (32, 22), (32, 45))
    {
        return MARK_WHITE;
    }
    let corner = 16;
    // A rounded square is every point within the corner's radius of the square inside it.
    if is_within(
        corner * FINE,
        (corner, corner),
        (GRID - corner, GRID - corner),
    ) {
        return MARK_BLUE;
    }
    CARD_BACKGROUND
}

#[cfg(test)]
mod tests;
