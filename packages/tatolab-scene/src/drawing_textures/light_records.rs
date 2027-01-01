// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The texels each light takes in the records texture.

use super::{LaidOutEnvironment, Texel, flag};
use openusd::gf::Mat4d;

use crate::scene_drawing::lights_and_camera::scale_of;
use crate::scene_drawing::{DrawnLight, DrawnLightKind, SceneDrawing};

/// How many texels a light takes in the records texture: its kind and size, its color and
/// whether it is lit from the environment's image, where it is and its cone's softness, which way
/// it faces and how soft its shadow's edges are, the two half sides of a rect or disk light's face with
/// whether its image is sRGB and how much of its light surfaces mirror, and that image's index in `images`, or the glowing surface a rect light with no image stands on:
/// whether an image is what that surface gives off, how bright the light is to its own glow, and its
/// material's index and 1.
pub const TEXELS_PER_LIGHT: usize = 7;

/// The first of a light's texels `placed_light_texels` writes, and how many it writes.
pub(super) const FIRST_PLACED_LIGHT_TEXEL: usize = 2;
pub(super) const PLACED_LIGHT_TEXELS: usize = 4;
/// The one of a light's texels that ends in whether its image is sRGB.
const TEXEL_OF_THE_SRGB_FLAG: usize = FIRST_PLACED_LIGHT_TEXEL + 2;
/// The one of a light's texels that names its image or the glow it stands on.
pub(super) const TEXEL_OF_THE_IMAGE_OR_GLOW: usize = 6;

/// Where one light stands, as a drawing places it again when its prim moves.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedLight {
    /// The world transform its record holds.
    pub world: Mat4d,
    /// The halves of the sides of the face a rect or disk light shines from, along its +X and
    /// its +Y: a disk's are its radius, and any other light's 0.
    pub half_sides: [f32; 2],
    /// Its radiance by its brightest channel, for a rect light with no image of its own that gives
    /// off light: it shines as the glowing surface it stands on does.
    pub radiance_like_a_glow: Option<f32>,
    /// What its record says it shines by, and how soft its shadow's edges are, below 0 for none,
    /// while it is not hidden.
    intensity: f32,
    shadow_softness: f32,
    /// Whether it shows an image across its face.
    has_image: bool,
    /// Whether it was hidden since it was laid out: its record has it give off nothing and cast no
    /// shadow.
    pub is_hidden: bool,
}

impl PlacedLight {
    pub(super) fn of(light: &DrawnLight) -> Self {
        Self::showing(light, light.texture.is_some())
    }

    /// Where `light` stands, which shows an image across its face where `has_image` says.
    fn showing(light: &DrawnLight, has_image: bool) -> Self {
        let radiance = light.intensity * light.color.iter().copied().fold(0.0, f32::max);
        let is_a_plain_rect = matches!(light.kind, DrawnLightKind::Rect { .. }) && !has_image;
        Self {
            world: light.world,
            half_sides: match light.kind {
                DrawnLightKind::Rect { width, height } => [width / 2.0, height / 2.0],
                DrawnLightKind::Disk { radius } => [radius; 2],
                _ => [0.0; 2],
            },
            radiance_like_a_glow: (is_a_plain_rect && radiance > 0.0).then_some(radiance),
            intensity: light.intensity,
            shadow_softness: if light.casts_shadow {
                light.shadow_softness
            } else {
                -1.0
            },
            has_image,
            is_hidden: false,
        }
    }

    /// Whether it gives off any light.
    pub(super) fn shines(&self) -> bool {
        !self.is_hidden && self.intensity > 0.0
    }

    /// Whether it stands on the glows `other` does, as far as the light itself goes.
    pub(super) fn stands_as(&self, other: &Self) -> bool {
        let told = |light: &Self| (light.world, light.half_sides, light.shines());
        told(self) == told(other)
    }

    /// What its record says it shines by, and how soft its shadow's edges are, below 0 for none.
    fn intensity_and_shadow_softness(&self) -> [f32; 2] {
        if self.is_hidden {
            [0.0, -1.0]
        } else {
            [self.intensity, self.shadow_softness]
        }
    }

    /// Hides or shows it, and writes that into `record`, its texels.
    pub(super) fn hide_or_show(&mut self, is_hidden: bool, record: &mut [Texel; TEXELS_PER_LIGHT]) {
        self.is_hidden = is_hidden;
        let [intensity, shadow_softness] = self.intensity_and_shadow_softness();
        record[0][1] = intensity;
        record[FIRST_PLACED_LIGHT_TEXEL + 1][3] = shadow_softness;
    }

    /// Has it shine as `light`, read again from the stage without its image, hidden where
    /// `is_hidden` says, and writes that into `record`, its texels: all but what says which image or
    /// glow it shines as.
    pub(super) fn shine_as(
        &mut self,
        light: &DrawnLight,
        is_hidden: bool,
        record: &mut [Texel; TEXELS_PER_LIGHT],
    ) {
        *self = Self {
            is_hidden,
            ..Self::showing(light, self.has_image)
        };
        if !self.has_image && self.radiance_like_a_glow.is_none() {
            record[TEXEL_OF_THE_IMAGE_OR_GLOW] = [0.0; 4];
        }
        let [lit_from_the_image, srgb] = [record[1][3], record[TEXEL_OF_THE_SRGB_FLAG][3]];
        let (shining, placed) = shining_and_placed_texels(light, self, lit_from_the_image, srgb);
        record[..FIRST_PLACED_LIGHT_TEXEL].copy_from_slice(&shining);
        record[FIRST_PLACED_LIGHT_TEXEL..TEXEL_OF_THE_IMAGE_OR_GLOW].copy_from_slice(&placed);
    }
}

/// The texels of a light's record that say where it is, which way it faces and the two half
/// sides of its face, each with what `beside` sets after its three numbers.
pub(super) fn placed_light_texels(
    light: &PlacedLight,
    beside: [f32; PLACED_LIGHT_TEXELS],
) -> [Texel; PLACED_LIGHT_TEXELS] {
    let [half_width, half_height] = light.half_sides.map(f64::from);
    let along = |way: [f64; 3]| light.world.transform_dir(way.into());
    let placed = [
        light.world.transform([0.0; 3].into()),
        // A light faces its -Z.
        along([0.0, 0.0, -1.0]).normalize(),
        along([half_width, 0.0, 0.0]),
        along([0.0, half_height, 0.0]),
    ];
    std::array::from_fn(|texel| {
        let [x, y, z]: [f64; 3] = placed[texel].into();
        [x as f32, y as f32, z as f32, beside[texel]]
    })
}

/// The path of `light` and its kind as an editor names it.
pub fn light_named(light: &DrawnLight) -> (String, &'static str) {
    (light.path.clone(), kind_named(light))
}

/// The kind of `light` as an editor names it.
pub(super) fn kind_named(light: &DrawnLight) -> &'static str {
    match light.kind {
        DrawnLightKind::Distant { .. } => "distant",
        DrawnLightKind::Sphere { .. } if light.cone_angle_degrees.is_some() => "spot",
        DrawnLightKind::Sphere { .. } => "sphere",
        DrawnLightKind::Rect { .. } => "rect",
        DrawnLightKind::Disk { .. } => "disk",
        DrawnLightKind::Dome { .. } => "dome",
    }
}

/// The kind number the record of `light` starts with, and the size it holds beside it.
fn light_kind_and_size(light: &DrawnLight) -> (f32, f32) {
    let [scale_x, scale_y, _] = scale_of(&light.world);
    let face_scale = (scale_x * scale_y).sqrt();
    match light.kind {
        // Its shadow's edges widen by the tangent of half the angle it is seen across, which a
        // quarter turn bounds.
        DrawnLightKind::Distant { angle_degrees } => {
            (0.0, (angle_degrees.min(90.0).to_radians() / 2.0).tan())
        }
        DrawnLightKind::Sphere { radius } => (1.0, radius),
        DrawnLightKind::Rect { width, height } => (2.0, (width * height).sqrt() / 2.0 * face_scale),
        DrawnLightKind::Disk { radius } => (3.0, radius * face_scale),
        DrawnLightKind::Dome { .. } => (4.0, 0.0),
    }
}

/// The texels of `light`'s record, which `placed` places, but for the last: what it shines by, and
/// where it stands. The flags say whether it is lit from the environment's image and whether its own
/// is sRGB.
fn shining_and_placed_texels(
    light: &DrawnLight,
    placed: &PlacedLight,
    lit_from_the_image: f32,
    srgb: f32,
) -> (
    [Texel; FIRST_PLACED_LIGHT_TEXEL],
    [Texel; PLACED_LIGHT_TEXELS],
) {
    let (kind, size) = light_kind_and_size(light);
    let cone = light
        .cone_angle_degrees
        .map_or(-2.0, |degrees| degrees.to_radians().cos());
    let [intensity, shadow_softness] = placed.intensity_and_shadow_softness();
    let [r, g, b] = light.color;
    let beside = [light.cone_softness, shadow_softness, srgb, light.mirrored];
    (
        [[kind, intensity, cone, size], [r, g, b, lit_from_the_image]],
        placed_light_texels(placed, beside),
    )
}

/// Pushes each of the drawing's lights' texels onto `records`, the dome light `environment` is
/// laid out from lit from its image, and a light's image named by its index in `images`. The glow a
/// light stands on is written by `LightsOnGlows`.
pub(super) fn push_light_records(
    records: &mut Vec<Texel>,
    drawing: &SceneDrawing,
    environment: Option<&LaidOutEnvironment>,
) {
    for (index, light) in drawing.lights.iter().enumerate() {
        // The dome light the environment's image is of is lit from it.
        let lit_from_the_image = environment.is_some_and(|lit| lit.light == index);
        let image = light
            .texture
            .and_then(|texture| Some((drawing.textures.get(texture)?, texture)));
        let srgb = image.is_some_and(|(texture, _)| !texture.texels.is_float());
        let (shining, placed) = shining_and_placed_texels(
            light,
            &PlacedLight::of(light),
            flag(lit_from_the_image),
            flag(srgb),
        );
        records.extend(shining);
        records.extend(placed);
        // The image's index in `images`, and 1 where the light has one.
        records.push(image.map_or([0.0; 4], |(_, texture)| [texture as f32, 0.0, 1.0, 0.0]));
    }
}
