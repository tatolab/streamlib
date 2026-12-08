// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn solid(pixel_width: u32, pixel_height: u32, rgba: [u8; 4]) -> Rgba8Image {
    let rgba_bytes = rgba
        .iter()
        .copied()
        .cycle()
        .take((pixel_width * pixel_height * 4) as usize)
        .collect();
    Rgba8Image::from_rgba_bytes(pixel_width, pixel_height, rgba_bytes).unwrap()
}

fn pixel_at(sheet: &Rgba8Image, x: usize, y: usize) -> [u8; 4] {
    let offset = (y * sheet.pixel_width as usize + x) * 4;
    sheet.rgba_bytes[offset..offset + 4].try_into().unwrap()
}

#[test]
fn tiles_are_shrunk_and_laid_out_row_by_row_with_gaps() {
    let red = solid(4, 2, [255, 0, 0, 255]);
    let blue = solid(4, 2, [0, 0, 255, 255]);

    let sheet = contact_sheet(&[vec![&red, &blue], vec![&blue, &red]], 2).unwrap();

    assert_eq!(sheet.pixel_width as usize, TILE_GAP + 2 * (2 + TILE_GAP));
    assert_eq!(sheet.pixel_height as usize, TILE_GAP + 2 * (1 + TILE_GAP));
    assert_eq!(pixel_at(&sheet, 0, 0), BACKGROUND);
    assert_eq!(pixel_at(&sheet, TILE_GAP, TILE_GAP), [255, 0, 0, 255]);
    assert_eq!(
        pixel_at(&sheet, TILE_GAP + 2 + TILE_GAP, TILE_GAP),
        [0, 0, 255, 255]
    );
    assert_eq!(
        pixel_at(&sheet, TILE_GAP, TILE_GAP + 1 + TILE_GAP),
        [0, 0, 255, 255]
    );
}

#[test]
fn a_shrunk_pixel_is_the_mean_of_its_block() {
    let stripes = Rgba8Image::from_rgba_bytes(2, 1, vec![0, 0, 0, 255, 200, 100, 50, 255]).unwrap();
    let two_rows = Rgba8Image::from_rgba_bytes(
        2,
        2,
        [stripes.rgba_bytes.clone(), stripes.rgba_bytes].concat(),
    )
    .unwrap();

    let sheet = contact_sheet(&[vec![&two_rows]], 2).unwrap();

    assert_eq!(pixel_at(&sheet, TILE_GAP, TILE_GAP), [100, 50, 25, 255]);
}

#[test]
fn ragged_rows_and_tiles_of_different_extents_are_refused() {
    let small = solid(4, 2, [0, 0, 0, 255]);
    let large = solid(8, 2, [0, 0, 0, 255]);

    assert!(contact_sheet(&[vec![&small, &small], vec![&small]], 2).is_err());
    assert!(contact_sheet(&[vec![&small, &large]], 2).is_err());
    assert!(contact_sheet(&[], 2).is_err());
}
