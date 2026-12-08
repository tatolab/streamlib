// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Every texture a stage's materials read, packed side by side into one image: rows of
//! textures, tallest first, each texture shrunk until the whole fits a texture the GPU takes.
//! The atlas is eight bits a channel while every texture is, and 16-bit floats once any is, so
//! a float texture keeps its values above 1.
//!
//! Each texture sits on a whole block of `ATLAS_GUTTER` texels, ringed by a gutter that
//! carries on its texels as they repeat past its edges, so each of the atlas's first
//! `ATLAS_MIP_LEVELS` mip levels averages no texture with its neighbour, and a read near an
//! edge of a repeating texture blends in its other side.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::scene_drawing::{DrawnTexture, TextureTexels};

/// The longest side a texture keeps in the atlas; a larger one is shrunk to it.
const LONGEST_TEXTURE_SIDE: u32 = 2048;

/// The longest side the atlas may have, which every GPU the runtime draws on takes.
const LONGEST_ATLAS_SIDE: u32 = 8192;

/// How many texels wide the ring around each texture is, and the block every texture starts
/// on.
pub const ATLAS_GUTTER: u32 = 16;

/// The most mip levels the atlas is read through: down to the level where a block of
/// `ATLAS_GUTTER` texels is one, so no level blends a texture with its neighbour.
pub const ATLAS_MIP_LEVELS: u32 = ATLAS_GUTTER.trailing_zeros() + 1;

/// Counts the atlases packed, so each has a number no other atlas in the process has.
static ATLASES_PACKED: AtomicU64 = AtomicU64::new(0);

/// The atlas's RGBA pixels, row by row from the top.
#[derive(Debug, PartialEq)]
pub enum AtlasTexels {
    /// Eight bits a channel, the atlas of textures that all are.
    Rgba8(Vec<u8>),
    /// A 16-bit float a channel, as the bits of an IEEE half, the atlas of textures any of which
    /// is float; an eight-bit texture's channels in it are its values over 255.
    Rgba16Float(Vec<u16>),
}

impl AtlasTexels {
    /// The texture format name the atlas is uploaded into.
    pub fn format_name(&self) -> &'static str {
        match self {
            Self::Rgba8(_) => "rgba8_unorm",
            Self::Rgba16Float(_) => "rgba16_float",
        }
    }

    /// The texels' bytes, a float's little-endian, as they are uploaded.
    pub fn bytes(&self) -> std::borrow::Cow<'_, [u8]> {
        match self {
            Self::Rgba8(rgba) => std::borrow::Cow::Borrowed(rgba),
            Self::Rgba16Float(halves) => {
                std::borrow::Cow::Owned(halves.iter().flat_map(|half| half.to_le_bytes()).collect())
            }
        }
    }
}

/// The atlas: its pixels and, for each texture, the rectangle it fills.
#[derive(Debug, PartialEq)]
pub struct PackedAtlas {
    pub texels: AtlasTexels,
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

/// The side a texture of `length` texels takes with its gutter on both sides, a whole number of
/// gutters.
fn with_gutters(length: u32) -> u32 {
    (length + 2 * ATLAS_GUTTER).div_ceil(ATLAS_GUTTER) * ATLAS_GUTTER
}

/// `sizes` laid out in rows, tallest first, each with its gutters, in an atlas as wide as the
/// widest texture or the square their areas make, whichever is wider; each place is the
/// texture's own, inside its gutters.
fn laid_out(inner: &[(u32, u32)]) -> Layout {
    let sizes: Vec<(u32, u32)> = inner
        .iter()
        .map(|&(width, height)| (with_gutters(width), with_gutters(height)))
        .collect();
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
        let (inner_width, inner_height) = inner[index];
        places[index] = (
            x + ATLAS_GUTTER,
            y + ATLAS_GUTTER,
            inner_width,
            inner_height,
        );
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
            texels: AtlasTexels::Rgba8(vec![255; 4]),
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
    let float = textures.iter().any(|texture| texture.texels.is_float());
    let texel_count = layout.width as usize * layout.height as usize * 4;
    let mut texels = if float {
        AtlasTexels::Rgba16Float(vec![0; texel_count])
    } else {
        AtlasTexels::Rgba8(vec![0; texel_count])
    };
    let mut rectangles = Vec::with_capacity(textures.len());
    let (atlas_width, atlas_height) = (layout.width as f32, layout.height as f32);
    for ((texture, &(width, height)), &(x, y, _, _)) in
        textures.iter().zip(&sizes).zip(&layout.places)
    {
        let place = Place {
            atlas_width: layout.width,
            x,
            y,
            width,
        };
        match &mut texels {
            AtlasTexels::Rgba8(rgba) => {
                place.copy_rows(rgba, &rgba8_at_size(texture, width, height));
            }
            AtlasTexels::Rgba16Float(halves) => {
                let placed: Vec<u16> = rgba32f_at_size(texture, width, height)
                    .into_iter()
                    .map(|channel| half::f16::from_f32(channel).to_bits())
                    .collect();
                place.copy_rows(halves, &placed);
            }
        }
        rectangles.push([
            (x as f32 + 0.5) / atlas_width,
            (y as f32 + 0.5) / atlas_height,
            (width as f32 - 1.0) / atlas_width,
            (height as f32 - 1.0) / atlas_height,
        ]);
    }
    PackedAtlas {
        texels,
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

/// Where one texture lands in the atlas, in pixels.
struct Place {
    atlas_width: u32,
    x: u32,
    y: u32,
    width: u32,
}

impl Place {
    /// `placed`, the texture's RGBA rows at its size in the atlas, copied into `atlas`, with the
    /// gutter around it carrying them on as they repeat.
    fn copy_rows<T: Copy>(&self, atlas: &mut [T], placed: &[T]) {
        let (width, gutter) = (self.width as usize, ATLAS_GUTTER as usize);
        let height = placed.len() / (width * 4);
        let atlas_width = self.atlas_width as usize;
        for row in 0..height + 2 * gutter {
            let from_row = (row + height * gutter - gutter) % height;
            let source = &placed[from_row * width * 4..(from_row + 1) * width * 4];
            let start =
                ((self.y as usize + row - gutter) * atlas_width + self.x as usize - gutter) * 4;
            let to = &mut atlas[start..start + (width + 2 * gutter) * 4];
            for (column, texel) in to.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let from = ((column + width * gutter - gutter) % width) * 4;
                texel.copy_from_slice(&source[from..from + 4]);
            }
        }
    }
}

/// The texture's eight-bit RGBA at `width` x `height`: its own pixels, borrowed, where they are
/// that size, shrunk where it is larger; one white texel stretched over the size where its
/// pixels do not make its own size.
fn rgba8_at_size(texture: &DrawnTexture, width: u32, height: u32) -> std::borrow::Cow<'_, [u8]> {
    const WHITE: [u8; 4] = [255; 4];
    let source = texture
        .texels
        .as_rgba8()
        .and_then(|rgba| {
            image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
                texture.width,
                texture.height,
                rgba,
            )
        })
        .filter(|_| texture.width > 0 && texture.height > 0)
        .unwrap_or_else(|| {
            image::ImageBuffer::from_raw(1, 1, WHITE.as_slice()).expect("one RGBA texel")
        });
    if source.dimensions() == (width, height) {
        return std::borrow::Cow::Borrowed(source.into_raw());
    }
    std::borrow::Cow::Owned(
        image::imageops::resize(
            &source,
            width,
            height,
            image::imageops::FilterType::Triangle,
        )
        .into_raw(),
    )
}

/// The texture's RGBA as floats at `width` x `height`, shrunk where it is larger, an eight-bit
/// texture's channels over 255; one white texel stretched over the size where its pixels do not
/// make its own size.
fn rgba32f_at_size(texture: &DrawnTexture, width: u32, height: u32) -> Vec<f32> {
    let floats: Vec<f32> = match &texture.texels {
        TextureTexels::Rgba8(rgba) => rgba
            .iter()
            .map(|&channel| f32::from(channel) / 255.0)
            .collect(),
        TextureTexels::Rgba16Float(halves) => halves
            .iter()
            .map(|&bits| half::f16::from_bits(bits).to_f32())
            .collect(),
    };
    let source = image::ImageBuffer::<image::Rgba<f32>, Vec<f32>>::from_raw(
        texture.width,
        texture.height,
        floats,
    )
    .filter(|_| texture.width > 0 && texture.height > 0)
    .unwrap_or_else(|| image::ImageBuffer::from_pixel(1, 1, image::Rgba([1.0; 4])));
    if source.dimensions() == (width, height) {
        return source.into_raw();
    }
    box_filtered(&source, width, height)
}

/// `source` at `width` x `height`, each texel the mean of the source texels it covers. Unlike
/// `image`'s resize, which clamps a float channel to 1, it keeps a float texture's values above
/// 1.
fn box_filtered(
    source: &image::ImageBuffer<image::Rgba<f32>, Vec<f32>>,
    width: u32,
    height: u32,
) -> Vec<f32> {
    let (source_width, source_height) = source.dimensions();
    // The source texels `index` of `length` target texels covers along a side of `source_length`.
    let covered = |index: u32, length: u32, source_length: u32| {
        let scale = |at: u32| (u64::from(at) * u64::from(source_length) / u64::from(length)) as u32;
        let first = scale(index);
        let past = scale(index + 1).max(first + 1).min(source_length);
        first..past
    };
    let mut filtered = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let rows = covered(y, height, source_height);
        for x in 0..width {
            let columns = covered(x, width, source_width);
            let mut sum = [0.0f32; 4];
            for row in rows.clone() {
                for column in columns.clone() {
                    let texel = source.get_pixel(column, row).0;
                    for (total, channel) in sum.iter_mut().zip(texel) {
                        *total += channel;
                    }
                }
            }
            let count = (rows.len() * columns.len()) as f32;
            filtered.extend(sum.map(|total| total / count));
        }
    }
    filtered
}
