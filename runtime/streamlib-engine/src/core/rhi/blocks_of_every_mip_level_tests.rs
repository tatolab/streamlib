// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::blocks_of_every_mip_level::BlocksOfEveryMipLevel;

/// A 10x6 chain is 10x6, 5x3, 2x1 and 1x1 pixels, so 3x2, 2x1, 1x1 and
/// 1x1 blocks.
#[test]
fn a_chain_of_no_whole_blocks_lays_each_level_after_the_one_before() {
    let blocks = BlocksOfEveryMipLevel {
        width: 10,
        height: 6,
        mip_level_count: 4,
    };
    assert_eq!(blocks.pixel_extent(), (3, 4), "10 blocks in rows of 3");
    let regions: Vec<_> = blocks
        .region_of_each_level()
        .map(|region| {
            (
                region.mip_level,
                (region.width, region.height),
                (region.buffer_row_length, region.buffer_image_height),
                region.buffer_offset,
            )
        })
        .collect();
    assert_eq!(
        regions,
        [
            (0, (10, 6), (12, 8), 0),
            (1, (5, 3), (8, 4), 6 * 16),
            (2, (2, 1), (4, 4), 8 * 16),
            (3, (1, 1), (4, 4), 9 * 16),
        ]
    );
}
