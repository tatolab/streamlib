// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn solid_color_image(pixel_width: u32, pixel_height: u32, rgb: [u8; 3]) -> Rgba8Image {
    let rgba_bytes = (0..pixel_width * pixel_height)
        .flat_map(|_| [rgb[0], rgb[1], rgb[2], 0xFF])
        .collect();
    Rgba8Image::from_rgba_bytes(pixel_width, pixel_height, rgba_bytes).unwrap()
}

#[test]
fn a_ctu_padded_decode_crops_to_the_reference_extent_before_it_is_scored() {
    let reference = solid_color_image(8, 4, [30, 60, 90]);
    let mut padded = reference.rgba_bytes.clone();
    // Two rows of the garbage a CTU-padded project carries past the crop.
    padded.extend(std::iter::repeat_n(0xA5u8, 8 * 2 * 4));
    let decoded = Rgba8Image::from_rgba_bytes(8, 6, padded).unwrap();

    assert_eq!(decoded.cropped_to(8, 4).unwrap().into_owned(), reference);
    assert!(
        decoded.cropped_to(8, 8).is_err(),
        "cropping up would invent rows nobody decoded"
    );
}

#[test]
fn a_grayscale_png_widens_to_rgba_rather_than_being_refused() {
    // Several of the solid fixtures are stored as 1-bit or 8-bit grayscale
    // because that is the narrowest encoding that fits them.
    let scratch = tempfile::tempdir().unwrap();
    let png_path = scratch.path().join("gray.png");
    let file = std::fs::File::create(&png_path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), 2, 2);
    encoder.set_color(png::ColorType::Grayscale);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&[0, 64, 128, 255])
        .unwrap();

    let read_back = Rgba8Image::read_png(&png_path).unwrap();
    assert_eq!(read_back.pixel_width, 2);
    assert_eq!(read_back.pixel_height, 2);
    assert_eq!(
        read_back.rgba_bytes,
        vec![
            0, 0, 0, 255, //
            64, 64, 64, 255, //
            128, 128, 128, 255, //
            255, 255, 255, 255,
        ]
    );
}

#[test]
fn a_written_png_reads_back_as_the_same_picture() {
    let scratch = tempfile::tempdir().unwrap();
    let png_path = scratch.path().join("written.png");
    let picture = Rgba8Image::from_rgba_bytes(
        2,
        1,
        vec![
            10, 20, 30, 255, //
            200, 100, 50, 128,
        ],
    )
    .unwrap();

    picture.write_png(&png_path).unwrap();

    assert_eq!(Rgba8Image::read_png(&png_path).unwrap(), picture);
}
