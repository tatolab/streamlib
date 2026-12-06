// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Every texture a stage's materials read, packed side by side into one image: rows of
//! textures, tallest first, each texture shrunk until the whole fits a texture the GPU takes.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::scene_drawing::DrawnTexture;

/// The longest side a texture keeps in the atlas; a larger one is shrunk to it.
const LONGEST_TEXTURE_SIDE: u32 = 2048;

/// The longest side the atlas may have, which every GPU the runtime draws on takes.
const LONGEST_ATLAS_SIDE: u32 = 8192;

/// Counts the atlases packed, so each has a number no other atlas in the process has.
static ATLASES_PACKED: AtomicU64 = AtomicU64::new(0);

/// The atlas: its pixels and, for each texture, the rectangle it fills.
#[derive(Debug, PartialEq)]
pub struct PackedAtlas {
    /// RGBA, eight bits a channel, row by row from the top.
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// For each texture, by its index, `[left, top, width, height]` as fractions of the atlas,
    /// from the centre of its first texel to the centre of its last, so a read inside it never
    /// blends in a neighbour.
    pub rectangles: Vec<[f32; 4]>,
    /// The path of each texture it holds, in order.
    pub paths: Vec<String>,
    /// A number no other atlas packed in this process has, so a reader can tell it already
    /// holds this one.
    pub generation: u64,
}

/// Where each texture lands, as `(x, y, width, height)` in pixels, and the atlas's size.
struct Layout {
    places: Vec<(u32, u32, u32, u32)>,
    width: u32,
    height: u32,
}

/// The sizes each texture takes when its longest side is at most `longest`.
fn shrunk_sizes(textures: &[DrawnTexture], longest: u32) -> Vec<(u32, u32)> {
    textures
        .iter()
        .map(|texture| {
            let side = texture.width.max(texture.height).max(1);
            if side <= longest {
                (texture.width.max(1), texture.height.max(1))
            } else {
                let shrink = |length: u32| {
                    ((u64::from(length) * u64::from(longest)) / u64::from(side)).max(1) as u32
                };
                (shrink(texture.width), shrink(texture.height))
            }
        })
        .collect()
}

/// `sizes` laid out in rows, tallest first, in an atlas as wide as the widest texture or the
/// square their areas make, whichever is wider.
fn laid_out(sizes: &[(u32, u32)]) -> Layout {
    let area: u64 = sizes
        .iter()
        .map(|&(width, height)| u64::from(width) * u64::from(height))
        .sum();
    let widest = sizes.iter().map(|&(width, _)| width).max().unwrap_or(1);
    let width = ((area as f64).sqrt().ceil() as u32)
        .next_power_of_two()
        .max(widest)
        .min(LONGEST_ATLAS_SIDE.max(widest));
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(sizes[index].1));
    let mut places = vec![(0, 0, 0, 0); sizes.len()];
    let (mut x, mut y, mut row_height) = (0u32, 0u32, 0u32);
    for index in order {
        let (texture_width, texture_height) = sizes[index];
        if x + texture_width > width {
            y += row_height;
            x = 0;
            row_height = 0;
        }
        places[index] = (x, y, texture_width, texture_height);
        x += texture_width;
        row_height = row_height.max(texture_height);
    }
    Layout {
        places,
        width,
        height: (y + row_height).max(1),
    }
}

/// `earlier` when it holds exactly `textures`, read from the same paths in the same order, or
/// `textures` packed into a new atlas.
pub fn packed_or_kept(
    textures: &[DrawnTexture],
    earlier: Option<Arc<PackedAtlas>>,
) -> Arc<PackedAtlas> {
    match earlier {
        Some(earlier)
            if earlier
                .paths
                .iter()
                .map(String::as_str)
                .eq(textures.iter().map(|texture| texture.path.as_str())) =>
        {
            earlier
        }
        _ => Arc::new(packed(textures)),
    }
}

/// `textures` packed into one atlas; a single white texel for none.
pub fn packed(textures: &[DrawnTexture]) -> PackedAtlas {
    let generation = ATLASES_PACKED.fetch_add(1, Ordering::Relaxed);
    if textures.is_empty() {
        return PackedAtlas {
            rgba: vec![255; 4],
            width: 1,
            height: 1,
            rectangles: Vec::new(),
            paths: Vec::new(),
            generation,
        };
    }
    let mut longest = LONGEST_TEXTURE_SIDE;
    let (sizes, layout) = loop {
        let sizes = shrunk_sizes(textures, longest);
        let layout = laid_out(&sizes);
        if (layout.width <= LONGEST_ATLAS_SIDE && layout.height <= LONGEST_ATLAS_SIDE)
            || longest == 1
        {
            break (sizes, layout);
        }
        longest /= 2;
    };
    let mut rgba = vec![0u8; layout.width as usize * layout.height as usize * 4];
    let mut rectangles = Vec::with_capacity(textures.len());
    let (atlas_width, atlas_height) = (layout.width as f32, layout.height as f32);
    for ((texture, &(width, height)), &(x, y, _, _)) in
        textures.iter().zip(&sizes).zip(&layout.places)
    {
        // The texture's own pixels, borrowed, or one white texel when they do not make its size.
        let white = [255u8; 4];
        let source = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
            texture.width,
            texture.height,
            &texture.rgba[..],
        )
        .filter(|_| texture.width > 0 && texture.height > 0)
        .unwrap_or_else(|| {
            image::ImageBuffer::from_raw(1, 1, white.as_slice()).expect("one RGBA texel")
        });
        let resized;
        let placed: &[u8] = if source.dimensions() == (width, height) {
            source.as_raw()
        } else {
            resized = image::imageops::resize(
                &source,
                width,
                height,
                image::imageops::FilterType::Triangle,
            );
            resized.as_raw()
        };
        let row_bytes = width as usize * 4;
        for (row, pixels) in placed.chunks_exact(row_bytes).enumerate() {
            let to = ((y as usize + row) * layout.width as usize + x as usize) * 4;
            rgba[to..to + row_bytes].copy_from_slice(pixels);
        }
        rectangles.push([
            (x as f32 + 0.5) / atlas_width,
            (y as f32 + 0.5) / atlas_height,
            (width as f32 - 1.0) / atlas_width,
            (height as f32 - 1.0) / atlas_height,
        ]);
    }
    PackedAtlas {
        rgba,
        width: layout.width,
        height: layout.height,
        rectangles,
        paths: textures
            .iter()
            .map(|texture| texture.path.clone())
            .collect(),
        generation,
    }
}
