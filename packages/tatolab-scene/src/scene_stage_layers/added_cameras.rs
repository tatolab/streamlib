// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The cameras layer: a USD Camera for each camera a Scene Camera node down the scene wire adds,
//! so it is looked through as a camera the scene file holds is.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use pyo3::FromPyObject;

use super::{AN_EMPTY_ADDED_LAYER, NOT_FINITE, is_finite, rows_of, write_transform_opinion};
use crate::gltf_scene_layer::unique_prim_name;
use crate::scene_refusal::SceneRefusal;

/// The name of the prim every added camera is placed under, at the stage's root.
pub const ADDED_CAMERAS_PRIM_NAME: &str = "AddedCameras";

/// Both sides of an added camera's frame, in tenths of a scene unit: square, so a picture wider
/// than it is high shows the field of view up and down, and a taller one across.
const APERTURE: f64 = 24.0;

/// One camera a Scene Camera node down the scene wire adds to the stage, as Python's
/// `AddedCamera` holds it.
#[derive(Debug, Clone, PartialEq, FromPyObject)]
pub struct AddedCamera {
    /// The node's name for it, which names its prim under [`ADDED_CAMERAS_PRIM_NAME`].
    pub name: String,
    /// Where it stands and which way it faces, as a `Transform`'s 16 numbers.
    pub placement: Option<[f64; 16]>,
    /// How much it sees along the shorter side of a picture, in degrees.
    pub field_of_view: f64,
}

impl AddedCamera {
    fn refused(&self, reason: String) -> SceneRefusal {
        SceneRefusal::unreadable(&PathBuf::from(format!("the camera {}", self.name)), reason)
    }
}

/// The cameras layer holding `cameras`, each a prim under [`ADDED_CAMERAS_PRIM_NAME`] named for
/// its node, and the path of each camera's prim in it.
pub(crate) fn usda_of_the_added_cameras(
    cameras: &[AddedCamera],
) -> Result<(String, Vec<String>), SceneRefusal> {
    if cameras.is_empty() {
        return Ok((AN_EMPTY_ADDED_LAYER.to_owned(), Vec::new()));
    }
    let mut paths = Vec::with_capacity(cameras.len());
    let mut usda = format!("{AN_EMPTY_ADDED_LAYER}\ndef Xform \"{ADDED_CAMERAS_PRIM_NAME}\"\n{{\n");
    let mut names = HashSet::new();
    for (index, camera) in cameras.iter().enumerate() {
        let name = unique_prim_name(Some(&camera.name), "Camera", index, &mut names);
        let field_of_view = camera.field_of_view;
        if !(field_of_view > 0.0 && field_of_view < 180.0) {
            return Err(camera.refused(format!(
                "its field of view is {field_of_view} degrees, which is not between 0 and 180"
            )));
        }
        let focal_length = APERTURE / (2.0 * (field_of_view / 2.0).to_radians().tan());
        // It clips nothing: a renderer draws between depths the scene itself settles.
        let _ = writeln!(
            usda,
            "    def Camera \"{name}\"\n    {{\n        \
             float focalLength = {focal_length}\n        \
             float horizontalAperture = {APERTURE}\n        \
             float verticalAperture = {APERTURE}\n        \
             float2 clippingRange = (0, 1e30)"
        );
        if let Some(placement) = camera.placement {
            let rows = rows_of(placement);
            if !is_finite(&rows) {
                return Err(camera.refused(NOT_FINITE.to_owned()));
            }
            write_transform_opinion(&mut usda, "        ", &rows);
        }
        usda.push_str("    }\n");
        paths.push(format!("/{ADDED_CAMERAS_PRIM_NAME}/{name}"));
    }
    usda.push_str("}\n");
    Ok((usda, paths))
}
