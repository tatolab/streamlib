// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The texels each material takes in the records texture.

use super::{MOST_IMAGES, Texel, flag};
use crate::scene_drawing::{
    DrawnMaterial, GltfTransmission, MaterialInput, NORMAL, OCCLUSION, OpacityMode, SceneDrawing,
    SurfaceHeights, TextureChannel, TextureCoordinatesRead, TexturePlacement, TextureRead,
    TextureWrap,
};

/// How many texels one material input takes: its value, then the index of its texture in
/// `images` with where on the surface it is read and how far that is moved, the texture's scale,
/// its bias, how it is read, and what its coordinates are multiplied by.
pub const TEXELS_PER_MATERIAL_INPUT: usize = 6;

/// Where on the surface a material input's texture is read: at the first set of texture
/// coordinates as they are, which reads no placement, or placed, or at the second set, placed.
pub const READ_AT_THE_FIRST_SET: f32 = 0.0;
const READ_AT_THE_FIRST_SET_PLACED: f32 = 1.0;
pub const READ_AT_THE_SECOND_SET: f32 = 2.0;

/// The material inputs, in the order a material record holds them.
const MATERIAL_INPUTS: usize = 8;

/// How many texels a material takes in the records texture: its opacity threshold, then each
/// input, then its height map.
pub const TEXELS_PER_MATERIAL: usize =
    1 + MATERIAL_INPUTS * TEXELS_PER_MATERIAL_INPUT + TEXELS_PER_HEIGHT_MAP;

/// How many texels a material's height map takes: the index of its texture in `images` plus one, 0
/// for none, its scale, its bias and the index of its channel; then its tiling and its offset.
const TEXELS_PER_HEIGHT_MAP: usize = 2;

/// A material input's value texel, its fourth float saying whether a texture feeds it, and
/// the texture read that feeds it, if one does.
fn input_texel<T: Copy>(
    input: &MaterialInput<T>,
    as_rgb: impl Fn(T) -> [f32; 3],
) -> (Texel, Option<&TextureRead>) {
    match input {
        MaterialInput::Value(value) => {
            let [r, g, b] = as_rgb(*value);
            ([r, g, b, 0.0], None)
        }
        MaterialInput::Texture(read) => ([0.0, 0.0, 0.0, 1.0], Some(read)),
    }
}

/// The value texel of an input only a texture can feed, `default` when none does, and that
/// texture's read.
fn optional_texture_texel(
    default: [f32; 3],
    read: Option<&TextureRead>,
) -> (Texel, Option<&TextureRead>) {
    let [r, g, b] = default;
    ([r, g, b, flag(read.is_some())], read)
}

fn channel_number(channel: TextureChannel) -> f32 {
    match channel {
        TextureChannel::Rgb => 0.0,
        TextureChannel::R => 1.0,
        TextureChannel::G => 2.0,
        TextureChannel::B => 3.0,
        TextureChannel::A => 4.0,
    }
}

fn wrap_number(wrap: TextureWrap) -> f32 {
    match wrap {
        TextureWrap::Repeat => 0.0,
        TextureWrap::Clamp => 1.0,
        TextureWrap::Mirror => 2.0,
        TextureWrap::Black => 3.0,
    }
}

/// The texels after a material input's value, as `TEXELS_PER_MATERIAL_INPUT` lists them, all zero
/// for an input no texture feeds.
fn texture_read_texels(read: Option<&TextureRead>) -> [Texel; TEXELS_PER_MATERIAL_INPUT - 1] {
    let Some(read) = read else {
        return [[0.0; 4]; TEXELS_PER_MATERIAL_INPUT - 1];
    };
    let TextureCoordinatesRead {
        of_the_second_set,
        placement,
    } = read.coordinates;
    let read_at = match (of_the_second_set, placement) {
        (true, _) => READ_AT_THE_SECOND_SET,
        (false, Some(_)) => READ_AT_THE_FIRST_SET_PLACED,
        (false, None) => READ_AT_THE_FIRST_SET,
    };
    let TexturePlacement { across, up, moved } = placement.unwrap_or_default();
    [
        [read.texture as f32, read_at, moved[0], moved[1]],
        read.scale,
        read.bias,
        [
            channel_number(read.channel),
            flag(read.srgb),
            wrap_number(read.wrap[0]),
            wrap_number(read.wrap[1]),
        ],
        [across[0], across[1], up[0], up[1]],
    ]
}

/// The texels of a material's height map, all zero for a material without one, and for one whose
/// map is past the images the shaders read.
fn height_map_texels(heights: Option<&SurfaceHeights>) -> [Texel; TEXELS_PER_HEIGHT_MAP] {
    let Some(heights) = heights.filter(|heights| heights.texture < MOST_IMAGES) else {
        return [[0.0; 4]; TEXELS_PER_HEIGHT_MAP];
    };
    let ([across, down], [offset_across, offset_down]) = (heights.tiling, heights.offset);
    [
        [
            (heights.texture + 1) as f32,
            heights.scale,
            heights.bias,
            heights.channel.index() as f32,
        ],
        [across, down, offset_across, offset_down],
    ]
}

/// The most `input` comes to: its value, or what its texture is scaled by.
fn most_of(input: &MaterialInput<f32>) -> f32 {
    match input {
        MaterialInput::Value(value) => *value,
        MaterialInput::Texture(read) => read.scale[0],
    }
}

/// Pushes each of the drawing's materials' texels onto `records`.
pub(super) fn push_material_records(records: &mut Vec<Texel>, drawing: &SceneDrawing) {
    for material in &drawing.materials {
        // Glass keeps the alpha cutting it away apart from its opacity, the share of light it
        // holds back.
        let cut_away = cut_away_glass(material);
        // The threshold, 1 where the opacity fades all of the surface's light or less than 0 by
        // the alpha glass is cut away below, 1 where a clear coat lies over the surface, and the
        // coat's roughness.
        let presence = match cut_away {
            Some(glass) => -glass.alpha_cutoff,
            None => flag(material.opacity_mode == OpacityMode::Presence),
        };
        let coated = most_of(&material.specular.clearcoat) > 0.0;
        let coat_roughness = if coated {
            most_of(&material.specular.clearcoat_roughness)
        } else {
            0.0
        };
        records.push([
            material.opacity_threshold,
            presence,
            flag(coated),
            coat_roughness,
        ]);
        let rgb = |value: [f32; 3]| value;
        let number = |value: f32| [value, value, value];
        let inputs: [(Texel, Option<&TextureRead>); MATERIAL_INPUTS] = [
            input_texel(&material.base_color, rgb),
            input_texel(&material.opacity, number),
            input_texel(&material.metallic, number),
            input_texel(&material.roughness, number),
            input_texel(&material.emissive, rgb),
            optional_texture_texel(NORMAL.default, material.normal.as_ref()),
            optional_texture_texel([OCCLUSION.default; 3], material.occlusion.as_ref()),
            input_texel(
                cut_away.map_or(&MaterialInput::Value(1.0), |glass| &glass.alpha),
                number,
            ),
        ];
        for (value, read) in inputs {
            records.push(value);
            records.extend(texture_read_texels(read));
        }
        records.extend(height_map_texels(material.heights().as_ref()));
    }
}

/// `material`'s glass, where its alpha cuts it away, apart from its opacity.
pub(super) fn cut_away_glass(material: &DrawnMaterial) -> Option<&GltfTransmission> {
    let glass = material.gltf_pbr()?.transmitting.as_ref()?;
    (glass.alpha_cutoff > 0.0).then_some(glass)
}
