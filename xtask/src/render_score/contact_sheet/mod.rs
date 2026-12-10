// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The contact sheet a PR shows: one row per shot, each row the shot's Cycles reference (or, for
//! footage, its ACES reference), EEVEE reference, capture and FLIP error map side by side.

use anyhow::Result;

use crate::rgba8_image::Rgba8Image;

/// The gap between tiles and around the sheet, in sheet pixels.
const TILE_GAP: usize = 8;

/// The sheet's background, a dark grey that a black frame still stands out against.
const BACKGROUND: [u8; 4] = [24, 24, 24, 0xFF];

/// Lay `rows` out as a grid, every tile shrunk by `shrink_factor` with a box filter. Every tile
/// must have the same extent, and every row the same number of tiles.
pub fn contact_sheet(rows: &[Vec<&Rgba8Image>], shrink_factor: u32) -> Result<Rgba8Image> {
    anyhow::ensure!(
        shrink_factor > 0,
        "a contact sheet cannot shrink its tiles by 0"
    );
    let first_tile = rows
        .first()
        .and_then(|row| row.first())
        .ok_or_else(|| anyhow::anyhow!("a contact sheet needs at least one tile"))?;
    let tile_extent = (first_tile.pixel_width, first_tile.pixel_height);
    let column_count = rows[0].len();
    for row in rows {
        anyhow::ensure!(
            row.len() == column_count,
            "every contact sheet row needs {column_count} tiles, one has {}",
            row.len()
        );
        for tile in row {
            anyhow::ensure!(
                (tile.pixel_width, tile.pixel_height) == tile_extent,
                "every tile must be {}x{}, one is {}x{}",
                tile_extent.0,
                tile_extent.1,
                tile.pixel_width,
                tile.pixel_height
            );
        }
    }

    let shrunk_width = (tile_extent.0 / shrink_factor) as usize;
    let shrunk_height = (tile_extent.1 / shrink_factor) as usize;
    let sheet_width = TILE_GAP + column_count * (shrunk_width + TILE_GAP);
    let sheet_height = TILE_GAP + rows.len() * (shrunk_height + TILE_GAP);
    let mut sheet: Vec<u8> = BACKGROUND
        .iter()
        .copied()
        .cycle()
        .take(sheet_width * sheet_height * 4)
        .collect();

    for (row_index, row) in rows.iter().enumerate() {
        for (column_index, tile) in row.iter().enumerate() {
            let left = TILE_GAP + column_index * (shrunk_width + TILE_GAP);
            let top = TILE_GAP + row_index * (shrunk_height + TILE_GAP);
            for y in 0..shrunk_height {
                for x in 0..shrunk_width {
                    let pixel = box_filtered_pixel(tile, x, y, shrink_factor as usize);
                    let sheet_offset = ((top + y) * sheet_width + left + x) * 4;
                    sheet[sheet_offset..sheet_offset + 4].copy_from_slice(&pixel);
                }
            }
        }
    }
    Rgba8Image::from_rgba_bytes(sheet_width as u32, sheet_height as u32, sheet)
}

/// The mean of the `factor × factor` block of `tile` that shrinks to `(x, y)`.
fn box_filtered_pixel(tile: &Rgba8Image, x: usize, y: usize, factor: usize) -> [u8; 4] {
    let tile_width = tile.pixel_width as usize;
    let mut sums = [0u32; 4];
    for block_y in 0..factor {
        for block_x in 0..factor {
            let offset = ((y * factor + block_y) * tile_width + x * factor + block_x) * 4;
            for (sum, sample) in sums.iter_mut().zip(&tile.rgba_bytes[offset..offset + 4]) {
                *sum += u32::from(*sample);
            }
        }
    }
    let block_area = (factor * factor) as u32;
    sums.map(|sum| ((sum + block_area / 2) / block_area) as u8)
}

#[cfg(test)]
mod tests;
