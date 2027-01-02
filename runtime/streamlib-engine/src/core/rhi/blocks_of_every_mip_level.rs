// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a buffer holds a block-compressed texture: the blocks of every mip
//! level, one level after another.

use super::texture::{Texture, mip_level_extent};
use crate::vulkan::rhi::ImageCopyRegion;
use streamlib_consumer_rhi::{PIXELS_ACROSS_A_BLOCK, PixelFormat};

/// The blocks of every mip level of a block-compressed texture as one picture
/// whose pixels are blocks: as wide as the first level has blocks across, its
/// rows holding each level's blocks straight after the level before's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BlocksOfEveryMipLevel {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) mip_level_count: u32,
}

impl BlocksOfEveryMipLevel {
    /// The pixel format whose pixel is the 16 bytes a block is.
    pub(crate) const PIXEL_FORMAT: PixelFormat = PixelFormat::Rgba32Float;

    const BYTES_PER_BLOCK: u64 = 16;

    /// The blocks of `texture`; `None` where its format is not
    /// block-compressed.
    pub(crate) fn of_the_texture(texture: &Texture) -> Option<Self> {
        texture.format().is_block_compressed().then(|| Self {
            width: texture.width(),
            height: texture.height(),
            mip_level_count: texture.mip_level_count(),
        })
    }

    /// The width and height of the picture of blocks, its last row filled out.
    pub(crate) fn pixel_extent(&self) -> (u32, u32) {
        let blocks_across = self.width.div_ceil(PIXELS_ACROSS_A_BLOCK);
        let block_count: u32 = (0..self.mip_level_count)
            .map(|level| {
                let (across, down) = self.blocks_across_and_down(level);
                across * down
            })
            .sum();
        (blocks_across, block_count.div_ceil(blocks_across.max(1)))
    }

    /// The region of a buffer copy that holds each level, the first first.
    pub(crate) fn region_of_each_level(self) -> impl Iterator<Item = ImageCopyRegion> {
        (0..self.mip_level_count).scan(0, move |buffer_offset, mip_level| {
            let (across, down) = self.blocks_across_and_down(mip_level);
            let (width, height) = mip_level_extent(self.width, self.height, mip_level);
            let region = ImageCopyRegion {
                width,
                height,
                buffer_offset: *buffer_offset,
                buffer_row_length: across * PIXELS_ACROSS_A_BLOCK,
                buffer_image_height: down * PIXELS_ACROSS_A_BLOCK,
                mip_level,
                array_layer: 0,
            };
            *buffer_offset += u64::from(across) * u64::from(down) * Self::BYTES_PER_BLOCK;
            Some(region)
        })
    }

    fn blocks_across_and_down(&self, mip_level: u32) -> (u32, u32) {
        let (width, height) = mip_level_extent(self.width, self.height, mip_level);
        (
            width.div_ceil(PIXELS_ACROSS_A_BLOCK),
            height.div_ceil(PIXELS_ACROSS_A_BLOCK),
        )
    }
}
