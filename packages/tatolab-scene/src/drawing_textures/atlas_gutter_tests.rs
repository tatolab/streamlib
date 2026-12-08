// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each texture the atlas packs sits in a gutter of its own texels repeating, so a mipmapped
//! read near its edge never takes in its neighbour.

use super::*;
use crate::scene_drawing::{DrawnTexture, TextureTexels};

#[test]
fn each_texture_starts_on_a_block_its_gutter_fills_with_its_texels_as_they_repeat() {
    let pair = DrawnTexture {
        path: "pair.png".to_owned(),
        width: 2,
        height: 1,
        texels: TextureTexels::Rgba8(vec![10, 20, 30, 255, 40, 50, 60, 255].into()),
    };
    let packed = atlas::packed(&[
        pair.clone(),
        DrawnTexture {
            path: "other.png".to_owned(),
            ..pair
        },
    ]);
    let AtlasTexels::Rgba8(rgba) = &packed.texels else {
        panic!("an eight-bit atlas")
    };
    let gutter = atlas::ATLAS_GUTTER as usize;
    let texel = |x: usize, y: usize| {
        let at = (y * packed.width as usize + x) * 4;
        rgba[at..at + 4].to_vec()
    };
    for [left, top, _, _] in &packed.rectangles {
        let x = (left * packed.width as f32 - 0.5).round() as usize;
        let y = (top * packed.height as f32 - 0.5).round() as usize;
        assert_eq!(
            (x % gutter, y % gutter),
            (0, 0),
            "a texture starts on a block"
        );
        assert_eq!(texel(x, y), [10, 20, 30, 255]);
        assert_eq!(
            texel(x - 1, y),
            [40, 50, 60, 255],
            "left of it lies its right edge"
        );
        assert_eq!(
            texel(x + 2, y),
            [10, 20, 30, 255],
            "right of it its left edge again"
        );
        assert_eq!(
            texel(x + 1, y - gutter),
            [40, 50, 60, 255],
            "above it its one row again"
        );
        assert_eq!(
            texel(x - gutter, y + gutter),
            [10, 20, 30, 255],
            "the corners too"
        );
    }
    assert_eq!(1 << (atlas::ATLAS_MIP_LEVELS - 1), atlas::ATLAS_GUTTER);
}
