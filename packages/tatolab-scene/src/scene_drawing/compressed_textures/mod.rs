// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A drawing's eight-bit textures as the BC7 blocks a graphics card samples them from, a quarter
//! of their texels' size: every mip level of each, compressed the first time a texture is seen,
//! as many at once as the machine has cores, and read from disk after.

mod kept_on_disk;
mod mip_levels;
#[cfg(test)]
mod tests;

use std::cmp::Reverse;
use std::path::Path;

use intel_tex_2::{RgbaSurface, bc7};

use self::kept_on_disk::{KeptOnDisk, name_of};
use self::mip_levels::{MipLevel, each_mip_level_of, extents_of_each_level};
use super::DrawnTexture;
use super::over_every_core::over_every_core;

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
    let mut all = vec![None; textures.len()];
    let mut largest_first: Vec<(usize, TexelsToCompress)> = textures
        .iter()
        .enumerate()
        .filter_map(|(index, texture)| Some((index, TexelsToCompress::of(texture)?)))
        .collect();
    if largest_first.is_empty() {
        return all;
    }
    largest_first.sort_by_key(|(_, texture)| Reverse(texture.texels.len()));
    let kept = KeptOnDisk::in_the_folder(kept_in);
    let compressed = over_every_core(&largest_first, |(_, texture)| {
        texture.kept_or_compressed(&kept)
    });
    for ((index, _), texture) in largest_first.iter().zip(compressed) {
        all[*index] = Some(texture);
    }
    kept.let_go_of_the_longest_unread();
    all
}

/// The eight-bit texels of a texture worth compressing.
struct TexelsToCompress<'a> {
    width: u32,
    height: u32,
    is_opaque: bool,
    texels: &'a [u8],
}

impl<'a> TexelsToCompress<'a> {
    /// Those of `texture`, or `None` where it is not worth compressing.
    fn of(texture: &'a DrawnTexture) -> Option<Self> {
        if texture.width.min(texture.height) < SHORTEST_SIDE {
            return None;
        }
        Some(Self {
            width: texture.width,
            height: texture.height,
            is_opaque: texture.is_opaque,
            texels: texture.texels.as_rgba8()?,
        })
    }

    /// Their blocks: those `kept`, or made now and kept.
    fn kept_or_compressed(&self, kept: &KeptOnDisk) -> CompressedTexture {
        let (blocks_across, rows_of_blocks) = extent_in_blocks(self.width, self.height);
        let byte_count = blocks_across as usize * rows_of_blocks as usize * BYTES_PER_BLOCK;
        let name = name_of(self.width, self.height, self.texels);
        let blocks = kept.read(&name, byte_count).unwrap_or_else(|| {
            let mut blocks = self.blocks_of_each_level();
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

    /// The BC7 blocks of every mip level, the first first.
    fn blocks_of_each_level(&self) -> Vec<u8> {
        let settings = if self.is_opaque {
            bc7::opaque_very_fast_settings()
        } else {
            bc7::alpha_very_fast_settings()
        };
        let mut blocks = Vec::new();
        each_mip_level_of(self.width, self.height, self.texels, |level| {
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
}

/// How many blocks across and down the picture of every mip level's blocks is, for a texture of
/// `width` x `height`.
fn extent_in_blocks(width: u32, height: u32) -> (u32, u32) {
    let blocks_across = width.div_ceil(TEXELS_ACROSS_A_BLOCK);
    let block_count: u32 = extents_of_each_level(width, height)
        .map(|(width, height)| {
            width.div_ceil(TEXELS_ACROSS_A_BLOCK) * height.div_ceil(TEXELS_ACROSS_A_BLOCK)
        })
        .sum();
    (blocks_across, block_count.div_ceil(blocks_across))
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
