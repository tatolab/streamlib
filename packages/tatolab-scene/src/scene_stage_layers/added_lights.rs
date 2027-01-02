// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The lights layer: a prim of UsdLux's own light types for each light a Light node down the
//! scene wire adds, so it is read, lit and shadowed as a light the scene file holds is.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use pyo3::FromPyObject;

use super::{
    AN_EMPTY_ADDED_LAYER, NOT_FINITE, is_finite, rows_of, usda_asset_path, write_transform_opinion,
};
use crate::gltf_scene_layer::unique_prim_name;
use crate::scene_refusal::SceneRefusal;

/// The name of the prim every added light is placed under, at the stage's root.
pub const ADDED_LIGHTS_PRIM_NAME: &str = "AddedLights";

/// One light a Light node down the scene wire adds to the stage, as Python's `AddedLight` holds
/// it.
#[derive(Debug, Clone, PartialEq, FromPyObject)]
pub struct AddedLight {
    /// The node's name for it, which names its prim under [`ADDED_LIGHTS_PRIM_NAME`].
    pub name: String,
    /// `distant`, `sphere`, `spot`, `rect`, `disk` or `dome`.
    pub kind: String,
    /// Where it is placed and which way it faces, as a `Transform`'s 16 numbers.
    pub placement: Option<[f64; 16]>,
    /// Whether it lights the scene.
    pub visible: bool,
    /// Its color in linear light.
    pub color: [f32; 3],
    /// How bright it is, the same light given off whatever its size.
    pub intensity: f32,
    /// How wide it is: a sphere's, spot's or disk's diameter, and a rect's side along its X.
    pub width: f32,
    /// A rect's side along its Y.
    pub height: f32,
    /// How wide across the sky a distant light is seen, in degrees.
    pub angle: f32,
    /// How far from the way it faces a spot shines, in degrees.
    pub cone_angle: f32,
    /// How much of a spot's cone fades out toward its edge, from 0 to 1.
    pub cone_softness: f32,
    /// Whether what it lights casts a shadow.
    pub casts_shadow: bool,
    /// How soft its shadow's edges are, 1 as its size makes them.
    pub shadow_softness: f32,
    /// The image a dome lights the scene from, or a rect shines through.
    pub image: Option<PathBuf>,
}

/// A light attribute's name and the number it takes.
type NumberOpinion = (&'static str, f32);

impl AddedLight {
    /// The UsdLux type of its prim.
    pub(crate) fn type_name(&self) -> Result<&'static str, SceneRefusal> {
        Ok(self.schema()?.0)
    }

    /// The UsdLux type of its prim and the opinions that type alone takes.
    fn schema(&self) -> Result<(&'static str, Vec<NumberOpinion>), SceneRefusal> {
        let radius = ("inputs:radius", self.width / 2.0);
        Ok(match self.kind.as_str() {
            "distant" => ("DistantLight", vec![("inputs:angle", self.angle)]),
            "sphere" => ("SphereLight", vec![radius]),
            "spot" => (
                "SphereLight",
                vec![
                    radius,
                    ("inputs:shaping:cone:angle", self.cone_angle),
                    ("inputs:shaping:cone:softness", self.cone_softness),
                ],
            ),
            "rect" => (
                "RectLight",
                vec![("inputs:width", self.width), ("inputs:height", self.height)],
            ),
            "disk" => ("DiskLight", vec![radius]),
            "dome" => ("DomeLight", Vec::new()),
            kind => {
                return Err(self.refused(format!("{kind:?} is not a kind of light")));
            }
        })
    }

    fn refused(&self, reason: String) -> SceneRefusal {
        SceneRefusal::unreadable(&PathBuf::from(format!("the light {}", self.name)), reason)
    }
}

/// The lights layer holding `lights`, each a prim under [`ADDED_LIGHTS_PRIM_NAME`] named for its
/// node, and the path of each light's prim in it.
pub(crate) fn usda_of_the_added_lights(
    lights: &[AddedLight],
) -> Result<(String, Vec<String>), SceneRefusal> {
    if lights.is_empty() {
        return Ok((AN_EMPTY_ADDED_LAYER.to_owned(), Vec::new()));
    }
    let mut paths = Vec::with_capacity(lights.len());
    let mut usda = format!("{AN_EMPTY_ADDED_LAYER}\ndef Xform \"{ADDED_LIGHTS_PRIM_NAME}\"\n{{\n");
    let mut names = HashSet::new();
    for (index, light) in lights.iter().enumerate() {
        let name = unique_prim_name(Some(&light.name), "Light", index, &mut names);
        let (schema, own) = light.schema()?;
        let shared = [
            ("inputs:intensity", light.intensity),
            ("inputs:shadow:softness", light.shadow_softness),
        ];
        let numbers: Vec<_> = shared.into_iter().chain(own).collect();
        let [red, green, blue] = light.color;
        if ![red, green, blue]
            .iter()
            .chain(numbers.iter().map(|(_, number)| number))
            .all(|number| number.is_finite())
        {
            return Err(light.refused("it holds a number that is not finite".to_owned()));
        }
        let _ = writeln!(usda, "    def {schema} \"{name}\"\n    {{");
        let _ = writeln!(
            usda,
            "        color3f inputs:color = ({red}, {green}, {blue})"
        );
        for (attribute, number) in numbers {
            let _ = writeln!(usda, "        float {attribute} = {number}");
        }
        let _ = writeln!(
            usda,
            "        bool inputs:normalize = true\n        bool inputs:shadow:enable = {}",
            light.casts_shadow
        );
        if let (Some(image), "DomeLight" | "RectLight") = (&light.image, schema) {
            let _ = writeln!(
                usda,
                "        asset inputs:texture:file = @{}@",
                usda_asset_path(image)?
            );
        }
        if let Some(placement) = light.placement {
            let rows = rows_of(placement);
            if !is_finite(&rows) {
                return Err(light.refused(NOT_FINITE.to_owned()));
            }
            write_transform_opinion(&mut usda, "        ", &rows);
        }
        if !light.visible {
            usda.push_str("        token visibility = \"invisible\"\n");
        }
        usda.push_str("    }\n");
        paths.push(format!("/{ADDED_LIGHTS_PRIM_NAME}/{name}"));
    }
    usda.push_str("}\n");
    Ok((usda, paths))
}
