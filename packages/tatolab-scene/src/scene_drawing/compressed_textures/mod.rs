// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A drawing's eight-bit textures as the BC7 blocks a graphics card samples them from, a quarter
//! of their texels' size: every mip level of each, compressed over all the machine's cores the
//! first time a texture is seen and read from disk after.

mod kept_on_disk;
mod mip_levels;
#[cfg(test)]
mod tests;

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use intel_tex_2::{RgbaSurface, bc7};

use self::kept_on_disk::{KeptOnDisk, name_of};
use self::mip_levels::{MipLevel, each_mip_level_of};
use super::DrawnTexture;

/// The shorter side a texture is worth compressing from: a smaller one takes little memory, and is
/// often a ramp or a flat color, which blocks show in.
const SHORTEST_SIDE: u32 = 64;

/// The texels one block covers each way.
const TEXELS_ACROSS_A_BLOCK: u32 = 4;

/// The bytes of one block.
const BYTES_PER_BLOCK: usize = 16;

/// A texture's blocks, those of each mip level after the level before's down to one texel, as the
/// rows of a picture of blocks as wide as the first level has blocks across, its last row filled
/// out with zeros.
#[derive(Debug, Clone, PartialEq)]
pub struct CompressedTexture {
    pub blocks_across: u32,
    pub rows_of_blocks: u32,
    pub blocks: Vec<u8>,
}

/// Each of `textures` compressed, or `None` for one that stays as it is: of floats, or too small to
/// be worth it. Blocks made now are kept in the folder `kept_in`, where the next time finds them;
/// one that cannot be written is only made again.
pub fn compressed(textures: &[&DrawnTexture], kept_in: &Path) -> Vec<Option<CompressedTexture>> {
    let kept = KeptOnDisk::in_the_folder(kept_in);
    let mut largest_first: Vec<(usize, &DrawnTexture, &[u8])> = textures
        .iter()
        .enumerate()
        .filter_map(|(index, texture)| Some((index, *texture, worth_compressing(texture)?)))
        .collect();
    largest_first.sort_by_key(|(_, _, texels)| Reverse(texels.len()));
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map_or(1, |threads| threads.get())
        .min(largest_first.len());
    let mut by_index: BTreeMap<usize, CompressedTexture> = std::thread::scope(|scope| {
        let compressing: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut compressed = Vec::new();
                    while let Some(&(index, texture, texels)) =
                        largest_first.get(next.fetch_add(1, Ordering::Relaxed))
                    {
                        compressed.push((index, kept_or_compressed(texture, texels, &kept)));
                    }
                    compressed
                })
            })
            .collect();
        compressing
            .into_iter()
            .flat_map(|thread| thread.join().unwrap_or_default())
            .collect()
    });
    kept.let_go_of_the_longest_unread();
    (0..textures.len())
        .map(|index| by_index.remove(&index))
        .collect()
}

/// The eight-bit texels of `texture` where it is worth compressing.
fn worth_compressing(texture: &DrawnTexture) -> Option<&[u8]> {
    (texture.width.min(texture.height) >= SHORTEST_SIDE)
        .then(|| texture.texels.as_rgba8())
        .flatten()
}

/// The blocks of `texture`, whose texels `texels` are: those `kept`, or made now and kept.
fn kept_or_compressed(
    texture: &DrawnTexture,
    texels: &[u8],
    kept: &KeptOnDisk,
) -> CompressedTexture {
    let (width, height) = (texture.width, texture.height);
    let (blocks_across, rows_of_blocks) = extent_in_blocks(width, height);
    let byte_count = blocks_across as usize * rows_of_blocks as usize * BYTES_PER_BLOCK;
    let name = name_of(width, height, texels);
    let blocks = kept.read(&name, byte_count).unwrap_or_else(|| {
        let mut blocks = blocks_of_each_level(width, height, texels, texture.is_opaque);
        blocks.resize(byte_count, 0);
        kept.write(&name, &blocks);
        blocks
    });
    CompressedTexture {
        blocks_across,
        rows_of_blocks,
        blocks,
    }
}

/// How many blocks across and down the picture of every mip level's blocks is, for a texture of
/// `width` x `height`.
fn extent_in_blocks(width: u32, height: u32) -> (u32, u32) {
    let blocks_across = width.div_ceil(TEXELS_ACROSS_A_BLOCK);
    let block_count: u32 = (0..u32::BITS - width.max(height).leading_zeros())
        .map(|level| {
            let side = |side: u32| (side >> level).max(1).div_ceil(TEXELS_ACROSS_A_BLOCK);
            side(width) * side(height)
        })
        .sum();
    (blocks_across, block_count.div_ceil(blocks_across))
}

/// The BC7 blocks of every mip level of a `width` x `height` texture of `texels`.
fn blocks_of_each_level(width: u32, height: u32, texels: &[u8], is_opaque: bool) -> Vec<u8> {
    // The fastest settings leave errors of a third of the range in fine grain; these, a tenth as
    // fast, stay within 45 dB.
    let settings = if is_opaque {
        bc7::opaque_very_fast_settings()
    } else {
        bc7::alpha_very_fast_settings()
    };
    let mut blocks = Vec::new();
    each_mip_level_of(width, height, texels, |level| {
        let whole_blocks = in_whole_blocks(level);
        blocks.extend(bc7::compress_blocks(
            &settings,
            &RgbaSurface {
                data: &whole_blocks.texels,
                width: whole_blocks.width,
                height: whole_blocks.height,
                stride: whole_blocks.width * 4,
            },
        ));
    });
    blocks
}

/// `level` widened and heightened to whole blocks, its last column and row repeated.
fn in_whole_blocks<'a>(level: &'a MipLevel<'a>) -> MipLevel<'a> {
    let width = level.width.next_multiple_of(TEXELS_ACROSS_A_BLOCK);
    let height = level.height.next_multiple_of(TEXELS_ACROSS_A_BLOCK);
    if (width, height) == (level.width, level.height) {
        return MipLevel {
            width,
            height,
            texels: (&*level.texels).into(),
        };
    }
    let texels = (0..height)
        .flat_map(|row| (0..width).map(move |column| (column, row)))
        .flat_map(|(column, row)| level.texel(column, row))
        .collect();
    MipLevel {
        width,
        height,
        texels,
    }
}
