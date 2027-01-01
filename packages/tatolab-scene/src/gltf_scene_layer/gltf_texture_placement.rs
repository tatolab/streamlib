// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where on a surface a glTF material reads a texture: which of the mesh's sets of texture
//! coordinates, and how `KHR_texture_transform` places the texture on them.

use gltf::json::Value;
use gltf::json::extensions::texture::TextureTransform;

/// The extension moving, turning and scaling the coordinates a texture is read at.
const TEXTURE_TRANSFORM_EXTENSION: &str = "KHR_texture_transform";

/// The primvar a mesh's texture coordinates `set` are written as: `st` for the first.
pub(super) fn primvar_of_the_set(set: u32) -> String {
    match set {
        0 => "st".to_owned(),
        _ => format!("st{set}"),
    }
}

/// A texture, and where a material reads it.
#[derive(Debug, Clone)]
pub(super) struct PlacedTexture<'document> {
    pub(super) texture: gltf::Texture<'document>,
    /// Which of the mesh's sets of texture coordinates it is read at.
    pub(super) set: u32,
    /// How those are placed on it, `None` for as they are.
    pub(super) placement: Option<TexturePlacement>,
}

impl<'document> PlacedTexture<'document> {
    /// The texture `info` names, where it says.
    pub(super) fn of_the_info(info: &gltf::texture::Info<'document>) -> Self {
        let transform = info.texture_transform();
        Self {
            texture: info.texture(),
            set: transform
                .as_ref()
                .and_then(|transform| transform.tex_coord())
                .unwrap_or_else(|| info.tex_coord()),
            placement: transform.map(|transform| TexturePlacement {
                offset: transform.offset(),
                rotation: transform.rotation(),
                scale: transform.scale(),
            }),
        }
    }

    /// `texture`, read at the coordinates `set` as the value `transform` of its info's
    /// `KHR_texture_transform` places it: for an info the glTF reader gives no type of its own.
    pub(super) fn of_an_untyped_info(
        texture: gltf::Texture<'document>,
        set: u32,
        transform: Option<&Value>,
    ) -> Result<Self, String> {
        let transform = transform
            .map(|value| gltf::json::deserialize::from_value::<TextureTransform>(value.clone()))
            .transpose()
            .map_err(|failure| {
                format!("a texture's {TEXTURE_TRANSFORM_EXTENSION} does not read: {failure}")
            })?;
        Ok(Self {
            texture,
            set: transform
                .as_ref()
                .and_then(|transform| transform.tex_coord)
                .unwrap_or(set),
            placement: transform.map(|transform| TexturePlacement {
                offset: transform.offset.0,
                rotation: transform.rotation.0,
                scale: transform.scale.0,
            }),
        })
    }

    /// The normal map `normal` names, where it says.
    pub(super) fn of_the_normal_map(
        normal: &gltf::material::NormalTexture<'document>,
    ) -> Result<Self, String> {
        Self::of_an_untyped_info(
            normal.texture(),
            normal.tex_coord(),
            normal.extension_value(TEXTURE_TRANSFORM_EXTENSION),
        )
    }

    /// The occlusion map `occlusion` names, where it says.
    pub(super) fn of_the_occlusion_map(
        occlusion: &gltf::material::OcclusionTexture<'document>,
    ) -> Result<Self, String> {
        Self::of_an_untyped_info(
            occlusion.texture(),
            occlusion.tex_coord(),
            occlusion.extension_value(TEXTURE_TRANSFORM_EXTENSION),
        )
    }

    /// `texture`, where its info `info`, as the JSON of an extension holds it, says.
    pub(super) fn of_the_json_info(
        texture: gltf::Texture<'document>,
        info: &Value,
    ) -> Result<Self, String> {
        let set = info
            .get("texCoord")
            .and_then(Value::as_u64)
            .and_then(|set| u32::try_from(set).ok())
            .unwrap_or(0);
        let transform = info
            .get("extensions")
            .and_then(|extensions| extensions.get(TEXTURE_TRANSFORM_EXTENSION));
        Self::of_an_untyped_info(texture, set, transform)
    }
}

/// How `KHR_texture_transform` places a texture: its coordinates are scaled, then turned by
/// `rotation` radians counter-clockwise, then moved by `offset`, with `v` running down the image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct TexturePlacement {
    offset: [f32; 2],
    rotation: f32,
    scale: [f32; 2],
}

/// The inputs of a `UsdTransform2d`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct UsdPlacement {
    pub(super) degrees: f32,
    pub(super) scale: [f32; 2],
    pub(super) translation: [f32; 2],
}

impl TexturePlacement {
    /// The same placement of USD's texture coordinates, whose `t` is one less glTF's `v`: the same
    /// scale and turn, and a move that takes the corner they start from with it.
    pub(super) fn in_usd(self) -> UsdPlacement {
        let (sine, cosine) = f64::from(self.rotation).sin_cos();
        let [across, down] = self.offset.map(f64::from);
        let scale_down = f64::from(self.scale[1]);
        UsdPlacement {
            degrees: self.rotation.to_degrees(),
            scale: self.scale,
            translation: [
                (sine * scale_down + across) as f32,
                (1.0 - cosine * scale_down - down) as f32,
            ],
        }
    }
}

#[cfg(test)]
mod tests;
