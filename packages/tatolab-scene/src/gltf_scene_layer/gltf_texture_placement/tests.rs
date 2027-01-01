// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{GltfTexturePlacement, UsdPlacement};

/// Where `placement` reads the USD coordinates `st`, as `UsdTransform2d` takes them.
fn read_at(placement: UsdPlacement, [s, t]: [f32; 2]) -> [f32; 2] {
    let (sine, cosine) = placement.degrees.to_radians().sin_cos();
    let (s, t) = (s * placement.scale[0], t * placement.scale[1]);
    [
        cosine * s - sine * t + placement.translation[0],
        sine * s + cosine * t + placement.translation[1],
    ]
}

/// The extension's own example: an offset of half the image down, a quarter turn and a scale of one
/// half show the lower left quarter of the image, turned clockwise.
#[test]
fn the_specifications_example_shows_the_lower_left_quarter_turned_clockwise() {
    let placement = GltfTexturePlacement {
        offset: [0.0, 1.0],
        rotation: std::f32::consts::FRAC_PI_2,
        scale: [0.5, 0.5],
    }
    .in_usd();

    // Each corner of the surface, by USD's coordinates, and the place of the image it shows.
    for (corner, shown) in [
        ([0.0, 1.0], [0.0, 0.0]),
        ([1.0, 1.0], [0.0, 0.5]),
        ([1.0, 0.0], [0.5, 0.5]),
        ([0.0, 0.0], [0.5, 0.0]),
    ] {
        let read = read_at(placement, corner);
        assert!(
            (read[0] - shown[0]).abs() < 1e-6 && (read[1] - shown[1]).abs() < 1e-6,
            "{corner:?} shows {read:?}, not {shown:?}"
        );
    }
}

#[test]
fn an_offset_moves_down_the_image_as_gltfs_v_runs() {
    let placement = GltfTexturePlacement {
        offset: [0.25, 0.125],
        rotation: 0.0,
        scale: [2.0, 4.0],
    }
    .in_usd();

    // glTF's (0.5, 0.25) reads (0.5 * 2 + 0.25, 0.25 * 4 + 0.125); USD's v runs the other way.
    assert_eq!(read_at(placement, [0.5, 0.75]), [1.25, 1.0 - 1.125]);
}
