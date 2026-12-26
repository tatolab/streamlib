// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Media Foundation's `RGB32` pixels, blue first with a fourth byte that means nothing, as opaque
//! RGBA.

fn write_a_bgrx_row_as_opaque_rgba(bgrx_row: &[u8], rgba_row: &mut [u8]) {
    for ([blue, green, red, _], rgba) in bgrx_row
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba_row.as_chunks_mut::<4>().0)
    {
        *rgba = [*red, *green, *blue, u8::MAX];
    }
}

/// The bytes a frame was decoded into, and where its rows lie in them.
#[derive(Debug, Clone, Copy)]
pub struct CapturedBgrxRows<'frame> {
    pub bytes: &'frame [u8],
    /// Where the top row starts.
    pub top_row_start: usize,
    /// From one row to the one below it; negative with the bottom row first in memory.
    pub stride_bytes: i32,
}

impl<'frame> CapturedBgrxRows<'frame> {
    /// `bytes` holding `height` rows and nothing before the first in memory.
    pub fn filling(bytes: &'frame [u8], height: u32, stride_bytes: i32) -> Self {
        let rows_below_the_top_in_memory = if stride_bytes < 0 {
            height.saturating_sub(1) as usize
        } else {
            0
        };
        Self {
            bytes,
            top_row_start: rows_below_the_top_in_memory
                .saturating_mul(stride_bytes.unsigned_abs() as usize),
            stride_bytes,
        }
    }

    /// Write every row over `rgba_pixels`, rows of `row_bytes` with no space between them, every
    /// pixel opaque; `None` where a row lies outside the bytes.
    pub fn write_as_opaque_rgba(&self, row_bytes: usize, rgba_pixels: &mut [u8]) -> Option<()> {
        for (row, rgba_row) in rgba_pixels.chunks_exact_mut(row_bytes.max(1)).enumerate() {
            let below_the_top = isize::try_from(row)
                .ok()?
                .checked_mul(isize::try_from(self.stride_bytes).ok()?)?;
            let start = self.top_row_start.checked_add_signed(below_the_top)?;
            let bgrx_row = self.bytes.get(start..start.checked_add(row_bytes)?)?;
            write_a_bgrx_row_as_opaque_rgba(bgrx_row, rgba_row);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests;
