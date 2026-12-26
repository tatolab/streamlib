// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A glTF node's camera as a USD `Camera` and its KHR_lights_punctual light as a USD light,
//! each a child prim of the node's `Xform`. Both look down their prim's -Z, as glTF's do.

use std::collections::HashSet;

use super::{UsdaLayer, unique_prim_name};

/// The focal length a glTF camera is written with, in USD's tenths of a scene unit; its
/// apertures are worked out from it so the field of view is glTF's.
const GLTF_CAMERA_FOCAL_LENGTH: f32 = 50.0;

/// The aspect ratio a glTF perspective camera that names none is written with.
const GLTF_CAMERA_ASPECT_WHEN_NONE: f32 = 16.0 / 9.0;

/// The far clipping distance a glTF perspective camera without one is written with: glTF's
/// infinite projection, as a finite distance.
const GLTF_CAMERA_FAR_WHEN_INFINITE: f32 = 1.0e6;

impl UsdaLayer {
    /// `camera` as a `Camera` prim at `depth`.
    pub(super) fn write_camera(
        &mut self,
        camera: &gltf::Camera,
        depth: usize,
        sibling_names: &mut HashSet<String>,
    ) -> Result<(), String> {
        let name = unique_prim_name(camera.name(), "Camera", camera.index(), sibling_names);
        self.prim("Camera", &name, depth, |layer| {
            let inner = depth + 1;
            match camera.projection() {
                gltf::camera::Projection::Perspective(perspective) => {
                    let aspect = perspective
                        .aspect_ratio()
                        .unwrap_or(GLTF_CAMERA_ASPECT_WHEN_NONE);
                    let vertical =
                        2.0 * GLTF_CAMERA_FOCAL_LENGTH * (perspective.yfov() / 2.0).tan();
                    let far = perspective.zfar().unwrap_or(GLTF_CAMERA_FAR_WHEN_INFINITE);
                    layer.line(inner, "token projection = \"perspective\"");
                    layer.line(
                        inner,
                        format_args!("float focalLength = {GLTF_CAMERA_FOCAL_LENGTH}"),
                    );
                    layer.line(inner, format_args!("float verticalAperture = {vertical}"));
                    layer.line(
                        inner,
                        format_args!("float horizontalAperture = {}", vertical * aspect),
                    );
                    layer.line(
                        inner,
                        format_args!("float2 clippingRange = ({}, {far})", perspective.znear()),
                    );
                }
                gltf::camera::Projection::Orthographic(orthographic) => {
                    // An orthographic camera's apertures are its view's width and height, in
                    // tenths of a scene unit.
                    layer.line(inner, "token projection = \"orthographic\"");
                    layer.line(
                        inner,
                        format_args!("float horizontalAperture = {}", orthographic.xmag() * 20.0),
                    );
                    layer.line(
                        inner,
                        format_args!("float verticalAperture = {}", orthographic.ymag() * 20.0),
                    );
                    layer.line(
                        inner,
                        format_args!(
                            "float2 clippingRange = ({}, {})",
                            orthographic.znear(),
                            orthographic.zfar()
                        ),
                    );
                }
            }
            Ok(())
        })
    }

    /// `light` as a `DistantLight`, or a `SphereLight` treated as a point for a point or spot
    /// light, at `depth`, with its color and its glTF intensity: lux for a directional light,
    /// candela for the others, which a point shines with from four times that USD intensity.
    pub(super) fn write_light(
        &mut self,
        light: &gltf::khr_lights_punctual::Light,
        depth: usize,
        sibling_names: &mut HashSet<String>,
    ) -> Result<(), String> {
        use gltf::khr_lights_punctual::Kind;
        let name = unique_prim_name(light.name(), "Light", light.index(), sibling_names);
        // A spot light's cone is its outer cone; its softer inner edge is not kept.
        let (type_name, api_schemas, cone_angle) = match light.kind() {
            Kind::Directional => ("DistantLight", None, None),
            Kind::Point => ("SphereLight", None, None),
            Kind::Spot {
                outer_cone_angle, ..
            } => ("SphereLight", Some("ShapingAPI"), Some(outer_cone_angle)),
        };
        let [red, green, blue] = light.color();
        let body = |layer: &mut UsdaLayer| {
            let inner = depth + 1;
            layer.line(
                inner,
                format_args!("color3f inputs:color = ({red}, {green}, {blue})"),
            );
            // A point shines in each direction a quarter of its USD intensity, and a glTF point
            // or spot light's intensity is what it shines in each direction, in candela.
            let intensity = if type_name == "SphereLight" {
                4.0 * light.intensity()
            } else {
                light.intensity()
            };
            layer.line(inner, format_args!("float inputs:intensity = {intensity}"));
            if type_name == "SphereLight" {
                layer.line(inner, "float inputs:radius = 0");
                layer.line(inner, "bool treatAsPoint = 1");
            } else {
                // Lux is what a surface facing it is lit by, whatever its angle.
                layer.line(inner, "bool inputs:normalize = 1");
            }
            if let Some(cone_angle) = cone_angle {
                layer.line(
                    inner,
                    format_args!(
                        "float inputs:shaping:cone:angle = {}",
                        cone_angle.to_degrees()
                    ),
                );
            }
            Ok(())
        };
        match api_schemas {
            Some(api_schemas) => {
                self.prim_with_api_schemas(type_name, &name, api_schemas, depth, body)
            }
            None => self.prim(type_name, &name, depth, body),
        }
    }
}
