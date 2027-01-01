// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The height map of a material, however the material names one.

use super::{DrawnMaterial, DrawnTexture, MaterialShading, TextureChannel, TextureRead};

/// A height map a material's surface is displaced by, and how it is read. The height at texture
/// coordinates `st`, in the stage's units along the surface's normal, is the map's `channel` at
/// `st * tiling - offset`, times `scale`, plus `bias`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceHeights {
    /// The index of the map in the stage's textures.
    pub texture: usize,
    pub channel: TextureChannel,
    pub scale: f32,
    pub bias: f32,
    pub tiling: [f32; 2],
    pub offset: [f32; 2],
}

impl SurfaceHeights {
    /// The farthest a height moves the surface, its map one of `textures`.
    pub(crate) fn reach(&self, textures: &[DrawnTexture]) -> f64 {
        let [least, most] = textures
            .get(self.texture)
            .map_or([0.0, 1.0], |map| map.texels.range_of(self.channel));
        [least, most]
            .map(|held| f64::from((self.bias + self.scale * held).abs()))
            .into_iter()
            .fold(f64::from(self.bias.abs()), f64::max)
    }

    /// The heights a Preview Surface's `read` gives, read past the map's edges as if it repeated.
    fn of_a_texture_read(read: &TextureRead) -> Self {
        let channel = match read.channel {
            TextureChannel::Rgb => TextureChannel::R,
            channel => channel,
        };
        let index = channel.index();
        let placement = read.coordinates.placement.unwrap_or_default();
        Self {
            texture: read.texture,
            channel,
            scale: read.scale[index],
            bias: read.bias[index],
            tiling: [placement.across[0], placement.up[1]],
            offset: placement.moved.map(|moved| -moved),
        }
    }
}

impl DrawnMaterial {
    /// The height map the material's surface is displaced by, if it has one: its MaterialX
    /// document's where one draws it.
    pub fn heights(&self) -> Option<SurfaceHeights> {
        match &self.shading {
            MaterialShading::MaterialXDocument(materialx) => materialx.heights,
            MaterialShading::PreviewSurfaceInMaterialX => self
                .displacement
                .as_ref()
                .map(SurfaceHeights::of_a_texture_read),
            _ => None,
        }
    }
}
