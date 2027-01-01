// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The mip levels of an eight-bit texture, each made from the one before as a graphics card's
//! linear blit makes it, so a compressed texture is read from the levels an uncompressed one is.

use std::borrow::Cow;

/// One mip level's RGBA texels, row by row from the top.
pub(super) struct MipLevel<'a> {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) texels: Cow<'a, [u8]>,
}

impl MipLevel<'_> {
    /// The texel at `column` and `row`, or the nearest one of its edge past it.
    pub(super) fn texel(&self, column: u32, row: u32) -> [u8; 4] {
        let column = column.min(self.width - 1) as usize;
        let row = row.min(self.height - 1) as usize;
        self.texels.as_chunks::<4>().0[row * self.width as usize + column]
    }

    /// The level after this one: half as wide and high, rounded down.
    fn halved(&self) -> MipLevel<'static> {
        let (width, height) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let columns = TexelsBlended::along(self.width, width);
        let rows = TexelsBlended::along(self.height, height);
        let mut texels = Vec::with_capacity(width as usize * height as usize * 4);
        for row in &rows {
            for column in &columns {
                let corners = [
                    (
                        self.texel(column.first, row.first),
                        column.toward_first() * row.toward_first(),
                    ),
                    (
                        self.texel(column.second, row.first),
                        column.toward_second * row.toward_first(),
                    ),
                    (
                        self.texel(column.first, row.second),
                        column.toward_first() * row.toward_second,
                    ),
                    (
                        self.texel(column.second, row.second),
                        column.toward_second * row.toward_second,
                    ),
                ];
                texels.extend([0, 1, 2, 3].map(|channel| {
                    let blended: f32 = corners
                        .iter()
                        .map(|(texel, weight)| f32::from(texel[channel]) * weight)
                        .sum();
                    (blended + 0.5) as u8
                }));
            }
        }
        MipLevel {
            width,
            height,
            texels: texels.into(),
        }
    }
}

/// The two texels along one side that one texel of the next level is blended from.
struct TexelsBlended {
    first: u32,
    second: u32,
    /// How much of the blend the second one is.
    toward_second: f32,
}

impl TexelsBlended {
    /// Those of each texel of a side of `to` texels, made from one of `from`.
    fn along(from: u32, to: u32) -> Vec<Self> {
        (0..to)
            .map(|texel| {
                let at = (f64::from(texel) + 0.5) * f64::from(from) / f64::from(to) - 0.5;
                let first = at.floor().max(0.0);
                Self {
                    first: first as u32,
                    second: (first as u32 + 1).min(from - 1),
                    toward_second: (at - first).max(0.0) as f32,
                }
            })
            .collect()
    }

    fn toward_first(&self) -> f32 {
        1.0 - self.toward_second
    }
}

/// Hand each mip level of a `width` x `height` texture of `texels` to `take`, down to the one of a
/// single texel.
pub(super) fn each_mip_level_of(
    width: u32,
    height: u32,
    texels: &[u8],
    mut take: impl FnMut(&MipLevel),
) {
    let mut level = MipLevel {
        width,
        height,
        texels: texels.into(),
    };
    take(&level);
    while level.width.max(level.height) > 1 {
        level = level.halved();
        take(&level);
    }
}
