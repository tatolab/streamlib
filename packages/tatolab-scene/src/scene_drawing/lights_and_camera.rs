// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stage's lights, by their UsdLux schema, and the camera a renderer looks through.

use openusd::{gf, usd};

use super::prim_transform::world_transform;
use super::{DrawnCamera, DrawnLight, DrawnLightKind};
use crate::scene_refusal::SceneRefusal;

/// A camera's focal length where it has none authored, as USD's schema defaults it.
const CAMERA_FOCAL_LENGTH_DEFAULT: f32 = 50.0;

/// A camera's horizontal aperture where it has none authored, as USD's schema defaults it.
const CAMERA_HORIZONTAL_APERTURE_DEFAULT: f32 = 20.955;

/// A camera's vertical aperture where it has none authored, as USD's schema defaults it.
const CAMERA_VERTICAL_APERTURE_DEFAULT: f32 = 15.2908;

/// A camera's clipping range where it has none authored, as USD's schema defaults it.
const CAMERA_CLIPPING_RANGE_DEFAULT: [f32; 2] = [1.0, 1_000_000.0];

fn number(prim: &usd::Prim, name: &str) -> Option<f32> {
    let attribute = prim.attribute(name);
    attribute.get::<f32>().ok().flatten().or_else(|| {
        attribute
            .get::<f64>()
            .ok()
            .flatten()
            .map(|value| value as f32)
    })
}

/// `prim` as a light, or `None` for a prim of `type_name` that is not one of UsdLux's lights.
pub fn drawn_light(
    stage: &usd::Stage,
    prim: &usd::Prim,
    type_name: &str,
) -> Result<Option<DrawnLight>, SceneRefusal> {
    let kind = match type_name {
        "DistantLight" => DrawnLightKind::Distant,
        "SphereLight" => {
            let treated_as_point = prim
                .attribute("treatAsPoint")
                .get::<bool>()
                .ok()
                .flatten()
                .unwrap_or(false);
            DrawnLightKind::Sphere {
                radius: if treated_as_point {
                    0.0
                } else {
                    number(prim, "inputs:radius").unwrap_or(0.5)
                },
            }
        }
        "RectLight" => DrawnLightKind::Rect {
            width: number(prim, "inputs:width").unwrap_or(1.0),
            height: number(prim, "inputs:height").unwrap_or(1.0),
        },
        "DiskLight" => DrawnLightKind::Disk {
            radius: number(prim, "inputs:radius").unwrap_or(0.5),
        },
        "DomeLight" => DrawnLightKind::Dome,
        _ => return Ok(None),
    };
    let color = prim
        .attribute("inputs:color")
        .get::<gf::Vec3f>()
        .ok()
        .flatten()
        .map_or([1.0; 3], |color| [color.x, color.y, color.z]);
    let intensity = number(prim, "inputs:intensity").unwrap_or(1.0)
        * 2f32.powf(number(prim, "inputs:exposure").unwrap_or(0.0));
    Ok(Some(DrawnLight {
        path: prim.path().to_string(),
        kind,
        world: world_transform(stage, prim.path())?,
        color,
        intensity,
        cone_angle_degrees: number(prim, "inputs:shaping:cone:angle")
            .filter(|angle| *angle < 180.0),
    }))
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
    Ok(DrawnCamera {
        path: prim.path().to_string(),
        world: world_transform(stage, prim.path())?,
        orthographic,
        focal_length: number(prim, "focalLength").unwrap_or(CAMERA_FOCAL_LENGTH_DEFAULT),
        horizontal_aperture: number(prim, "horizontalAperture")
            .unwrap_or(CAMERA_HORIZONTAL_APERTURE_DEFAULT),
        vertical_aperture: number(prim, "verticalAperture")
            .unwrap_or(CAMERA_VERTICAL_APERTURE_DEFAULT),
        clipping_range,
    })
}
