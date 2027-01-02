// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stage's lights, by their UsdLux schema, and the camera a renderer looks through.

use std::collections::HashMap;

use openusd::gf::Mat4d;
use openusd::{gf, usd, vt};

use super::{
    DecodedTextures, DrawnCamera, DrawnLight, DrawnLightKind, DrawnTexture, UnreadableTexture,
    UpAxis, number_of, up_axis_of, world_transform,
};
use crate::scene_refusal::SceneRefusal;

/// The attributes of a camera's lens an animation or a wire changes, each with what USD's schema
/// defaults it to.
pub const LENS_ATTRIBUTES: [(&str, f32); 3] = [
    ("focalLength", 50.0),
    ("fStop", 0.0),
    ("focusDistance", 0.0),
];

/// A camera's horizontal aperture where it has none authored, as USD's schema defaults it.
const CAMERA_HORIZONTAL_APERTURE_DEFAULT: f32 = 20.955;

/// A camera's vertical aperture where it has none authored, as USD's schema defaults it.
const CAMERA_VERTICAL_APERTURE_DEFAULT: f32 = 15.2908;

/// A camera's clipping range where it has none authored, as USD's schema defaults it.
const CAMERA_CLIPPING_RANGE_DEFAULT: [f32; 2] = [1.0, 1_000_000.0];

impl DrawnCamera {
    /// Its apertures and focal length are in tenths of a scene unit.
    pub(crate) const APERTURE_UNITS_PER_SCENE_UNIT: f64 = 10.0;

    /// How far a perspective lens's frame reaches across and up at a distance of one, half each
    /// way: the tangents of half its angles of view.
    pub fn tan_half_angles(&self) -> [f64; 2] {
        [self.horizontal_aperture, self.vertical_aperture]
            .map(|aperture| f64::from(aperture) / (2.0 * f64::from(self.focal_length)))
    }

    /// How wide the lens's opening is, in scene units: 0 for one that focuses everything.
    pub fn opening(&self) -> f64 {
        if self.orthographic || self.f_stop <= 0.0 {
            return 0.0;
        }
        f64::from(self.focal_length) / Self::APERTURE_UNITS_PER_SCENE_UNIT / f64::from(self.f_stop)
    }
}

fn number(prim: &usd::Prim, name: &str) -> Option<f32> {
    number_of(&prim.attribute(name)).map(|value| value as f32)
}

/// The attributes of a light that change nothing of a drawing but how the light itself shines.
const HOW_A_LIGHT_SHINES: [&str; 13] = [
    "inputs:angle",
    "inputs:color",
    "inputs:exposure",
    "inputs:height",
    "inputs:intensity",
    "inputs:normalize",
    "inputs:radius",
    "inputs:shadow:enable",
    "inputs:shadow:softness",
    "inputs:shaping:cone:angle",
    "inputs:shaping:cone:softness",
    "inputs:specular",
    "inputs:width",
];

/// Whether `attribute` of a light says how it shines, and nothing else.
pub(crate) fn says_how_a_light_shines(attribute: &str) -> bool {
    HOW_A_LIGHT_SHINES.contains(&attribute)
}

/// The types of the lights a drawing has shine otherwise alone; a dome's image is laid out with it.
pub(crate) const LIGHTS_THAT_SHINE_ALONE: [&str; 4] =
    ["DistantLight", "SphereLight", "RectLight", "DiskLight"];

/// Whether `value` is of a type an attribute that says how a light shines is read as.
pub(crate) fn is_read_of_a_light(value: &vt::Value) -> bool {
    matches!(
        value,
        vt::Value::Float(_) | vt::Value::Double(_) | vt::Value::Bool(_) | vt::Value::Vec3f(_)
    )
}

/// How wide a distant light that authors no angle is seen: the sun's, as USD's `DistantLight` is.
const DISTANT_LIGHT_ANGLE_DEGREES: f32 = 0.53;

/// How many times longer `world` makes what lies along its X, its Y and its Z.
pub fn scale_of(world: &gf::Mat4d) -> [f32; 3] {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .map(|axis: [f64; 3]| world.transform_dir(axis.into()).length() as f32)
}

/// The values of a light's attributes, each as the stage has it but for those said otherwise.
pub(crate) struct LightValues<'a> {
    pub prim: &'a usd::Prim,
    /// The attributes of it that hold another value than the stage has for them.
    pub said_otherwise: Option<&'a HashMap<String, vt::Value>>,
}

impl LightValues<'_> {
    fn value<T: vt::FromValue>(&self, name: &str) -> Option<T>
    where
        T::Error: Into<openusd::Error>,
    {
        match self.said_otherwise.and_then(|values| values.get(name)) {
            Some(value) => T::try_from(value.clone()).ok(),
            None => self.prim.attribute(name).get::<T>().ok().flatten(),
        }
    }

    fn number(&self, name: &str) -> Option<f32> {
        (self.value::<f64>(name).map(|value| value as f32)).or_else(|| self.value(name))
    }

    /// The value as a switch: a wire into a light that authors no such bool drives it as a number, on
    /// from one half.
    fn switch(&self, name: &str) -> Option<bool> {
        (self.value(name)).or_else(|| self.number(name).map(|on| on >= 0.5))
    }
}

/// `light` of `stage`, standing at `world`, or `None` where it is of a `type_name` that is not one of
/// UsdLux's lights.
pub(crate) fn drawn_light(
    stage: &usd::Stage,
    light: &LightValues,
    type_name: &str,
    world: Mat4d,
) -> Result<Option<DrawnLight>, SceneRefusal> {
    // Every size of a light is measured in the world, where what it lights is.
    let [scale_x, scale_y, scale_z] = scale_of(&world);
    let kind = match type_name {
        "DistantLight" => DrawnLightKind::Distant {
            angle_degrees: light
                .number("inputs:angle")
                .filter(|angle| (0.0..=180.0).contains(angle))
                .unwrap_or(DISTANT_LIGHT_ANGLE_DEGREES),
        },
        "SphereLight" => {
            let treated_as_point = light.value("treatAsPoint").unwrap_or(false);
            DrawnLightKind::Sphere {
                radius: if treated_as_point {
                    0.0
                } else {
                    light.number("inputs:radius").unwrap_or(0.5)
                        * (scale_x * scale_y * scale_z).cbrt()
                },
            }
        }
        "RectLight" => DrawnLightKind::Rect {
            width: light.number("inputs:width").unwrap_or(1.0),
            height: light.number("inputs:height").unwrap_or(1.0),
        },
        "DiskLight" => DrawnLightKind::Disk {
            radius: light.number("inputs:radius").unwrap_or(0.5),
        },
        "DomeLight" => DrawnLightKind::Dome {
            pole_is_z: match token(light.prim, "poleAxis").as_deref() {
                Some("Z") => true,
                Some("Y") => false,
                _ => up_axis_of(stage) == UpAxis::Z,
            },
        },
        _ => return Ok(None),
    };
    let color = light
        .value::<gf::Vec3f>("inputs:color")
        .map_or([1.0; 3], |color| [color.x, color.y, color.z]);
    let radiance = light.number("inputs:intensity").unwrap_or(1.0)
        * 2f32.powf(light.number("inputs:exposure").unwrap_or(0.0));
    // A light that normalizes its power gives the same power whatever its size.
    let normalized = light.value("inputs:normalize").unwrap_or(false);
    let intensity = match kind {
        // What a surface facing it is lit by: its radiance over the disk it is seen as. One seen
        // as a point has no disk, and lights as if it normalized.
        DrawnLightKind::Distant { angle_degrees } if !normalized && angle_degrees > 0.0 => {
            let sine = (angle_degrees.to_radians() / 2.0).sin();
            radiance * std::f32::consts::PI * sine * sine
        }
        DrawnLightKind::Rect { width, height }
            if normalized && width * height * scale_x * scale_y > 0.0 =>
        {
            radiance / (width * height * scale_x * scale_y)
        }
        DrawnLightKind::Disk { radius } if normalized && radius * scale_x * scale_y > 0.0 => {
            radiance / (std::f32::consts::PI * radius * radius * scale_x * scale_y)
        }
        // A sphere shines in each direction its radiance times the disk it shows, which over its
        // surface's area is a quarter of its intensity; a point has no area, and shines as that.
        DrawnLightKind::Sphere { radius } if normalized || radius <= 0.0 => radiance / 4.0,
        DrawnLightKind::Sphere { radius } => radiance * std::f32::consts::PI * radius * radius,
        _ => radiance,
    };
    Ok(Some(DrawnLight {
        path: light.prim.path().to_string(),
        kind,
        world,
        color,
        intensity,
        cone_angle_degrees: light
            .number("inputs:shaping:cone:angle")
            .filter(|angle| *angle < 180.0),
        cone_softness: light
            .number("inputs:shaping:cone:softness")
            .unwrap_or(0.0)
            .clamp(0.0, 1.0),
        casts_shadow: light.switch("inputs:shadow:enable").unwrap_or(true),
        shadow_softness: light
            .number("inputs:shadow:softness")
            .filter(|softness| softness.is_finite())
            .unwrap_or(1.0)
            .max(0.0),
        mirrored: light
            .number("inputs:specular")
            .filter(|share| share.is_finite())
            .unwrap_or(1.0)
            .max(0.0),
        texture: None,
    }))
}

/// The path of the image the rect light `prim` shows across its face, as resolved, if it names
/// one.
pub fn rect_light_image(prim: &usd::Prim) -> Option<String> {
    let file = prim
        .attribute("inputs:texture:file")
        .get::<openusd::sdf::AssetPath>()
        .ok()
        .flatten()?;
    let resolved = super::drawn_materials::resolved_asset_path(&file);
    (!resolved.is_empty()).then_some(resolved)
}

fn token(prim: &usd::Prim, name: &str) -> Option<String> {
    prim.attribute(name)
        .get::<openusd::tf::Token>()
        .ok()
        .flatten()
        .map(|token| token.as_str().to_owned())
}

/// The latitude-longitude image the dome light `prim` names, decoded the first time the stage
/// reads it, or `None` for a dome with no image or one that cannot be read, which is recorded
/// in `unreadable_textures` with why.
pub fn dome_image(
    prim: &usd::Prim,
    decoded: &mut DecodedTextures,
    unreadable_textures: &mut Vec<UnreadableTexture>,
) -> Option<DrawnTexture> {
    let file = prim
        .attribute("inputs:texture:file")
        .get::<openusd::sdf::AssetPath>()
        .ok()
        .flatten()?;
    let resolved = super::drawn_materials::resolved_asset_path(&file);
    let read = match token(prim, "inputs:texture:format").as_deref() {
        None | Some("automatic" | "latlong") => decoded
            .by_path
            .entry(resolved.clone())
            .or_insert_with(|| super::decoded_textures::decoded_texture(&resolved))
            .clone(),
        Some(format) => Err(format!(
            "its dome light lays it out as {format}, and a dome light is drawn from a latlong \
             image"
        )),
    };
    match read {
        Ok(texture) => Some(texture),
        Err(reason) => {
            super::drawn_materials::note_unreadable(unreadable_textures, &resolved, reason);
            None
        }
    }
}

/// The camera `prim`, with USD's defaults for what it leaves unauthored.
pub fn drawn_camera(stage: &usd::Stage, prim: &usd::Prim) -> Result<DrawnCamera, SceneRefusal> {
    let orthographic = prim
        .attribute("projection")
        .get::<openusd::tf::Token>()
        .ok()
        .flatten()
        .is_some_and(|projection| projection.as_str() == "orthographic");
    let clipping_range = prim
        .attribute("clippingRange")
        .get::<gf::Vec2f>()
        .ok()
        .flatten()
        .map_or(CAMERA_CLIPPING_RANGE_DEFAULT, |range| [range.x, range.y]);
    let [focal_length, f_stop, focus_distance] =
        LENS_ATTRIBUTES.map(|(name, default)| number(prim, name).unwrap_or(default));
    Ok(DrawnCamera {
        path: prim.path().to_string(),
        world: world_transform(stage, prim.path())?,
        orthographic,
        focal_length,
        horizontal_aperture: number(prim, "horizontalAperture")
            .unwrap_or(CAMERA_HORIZONTAL_APERTURE_DEFAULT),
        vertical_aperture: number(prim, "verticalAperture")
            .unwrap_or(CAMERA_VERTICAL_APERTURE_DEFAULT),
        clipping_range,
        f_stop,
        focus_distance,
    })
}
