// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Media Foundation's `RGB32` pixels, blue first with a fourth byte that means nothing, as opaque
//! RGBA.

/// Write `bgrx_row` over `rgba_row`, which is as long, every pixel opaque.
pub fn write_a_bgrx_row_as_opaque_rgba(bgrx_row: &[u8], rgba_row: &mut [u8]) {
    for ([blue, green, red, _], rgba) in bgrx_row
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba_row.as_chunks_mut::<4>().0)
    {
        *rgba = [*red, *green, *blue, u8::MAX];
    }
}

/// Where the row `row` from the top starts in a buffer holding `height` rows `stride_bytes` apart,
/// a negative stride placing the bottom row first; `None` past what memory can hold.
pub fn start_of_the_row_from_the_top(row: u32, height: u32, stride_bytes: i32) -> Option<usize> {
    let row_in_memory = if stride_bytes < 0 {
        height.checked_sub(row)?.checked_sub(1)?
    } else {
        row
    };
    usize::try_from(row_in_memory)
        .ok()?
        .checked_mul(usize::try_from(stride_bytes.unsigned_abs()).ok()?)
}

#[cfg(test)]
mod tests;
