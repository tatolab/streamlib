// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where on a surface a material's textures are read: at which of its mesh's texture coordinates,
//! and how those are placed on each.

use std::borrow::Cow;

use openusd::{gf, usd};

use super::drawn_materials::{
    MOST_CONNECTION_HOPS, connection_source, holding_the_value_of, primvar_named_by, shader_id,
};
use super::{DEFAULT_TEXTURE_COORDINATES_PRIMVAR, DrawnMaterial, MaterialShading, number_of};

/// The shader id of the node scaling, turning and moving the coordinates a texture is read at.
const TRANSFORM_2D_ID: &str = "UsdTransform2d";

/// Where a texture is read, of the sets of texture coordinates its material names.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextureCoordinatesRead {
    /// Whether it is read at the second set the material names, rather than the first.
    pub of_the_second_set: bool,
    /// How they are placed on the texture, `None` for as they are.
    pub placement: Option<TexturePlacement>,
}

/// Texture coordinates `st` placed on a texture: read at `(across . st, up . st) + moved`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TexturePlacement {
    pub across: [f32; 2],
    pub up: [f32; 2],
    pub moved: [f32; 2],
}

impl Default for TexturePlacement {
    /// The coordinates as they are.
    fn default() -> Self {
        Self {
            across: [1.0, 0.0],
            up: [0.0, 1.0],
            moved: [0.0; 2],
        }
    }
}

impl TexturePlacement {
    /// Where on the texture the coordinates `st` are.
    pub fn of(&self, st: [f32; 2]) -> [f32; 2] {
        let along = |row: [f32; 2], moved: f32| row[0] * st[0] + row[1] * st[1] + moved;
        [
            along(self.across, self.moved[0]),
            along(self.up, self.moved[1]),
        ]
    }

    /// The placement a `UsdTransform2d` makes: scaled, then turned counter-clockwise, then moved.
    fn of_a_transform(degrees: f64, scale: [f64; 2], moved: [f64; 2]) -> Self {
        let (sine, cosine) = degrees.to_radians().sin_cos();
        Self {
            across: [cosine * scale[0], -sine * scale[1]].map(|share| share as f32),
            up: [sine * scale[0], cosine * scale[1]].map(|share| share as f32),
            moved: moved.map(|share| share as f32),
        }
    }

    /// The coordinates placed by `first` and then by this.
    fn after(&self, first: &Self) -> Self {
        let through = |row: [f32; 2]| {
            std::array::from_fn(|axis| row[0] * first.across[axis] + row[1] * first.up[axis])
        };
        Self {
            across: through(self.across),
            up: through(self.up),
            moved: self.of(first.moved),
        }
    }
}

/// The name of the primvar the texture read `texture_prim` takes its coordinates from, where its
/// `inputs:st` leads to one, and how each `UsdTransform2d` on the way places them.
pub(super) fn coordinates_feeding(
    stage: &usd::Stage,
    texture_prim: &usd::Prim,
) -> (Option<String>, Option<TexturePlacement>) {
    let mut coordinates = texture_prim.attribute("inputs:st");
    let mut placement: Option<TexturePlacement> = None;
    for _ in 0..MOST_CONNECTION_HOPS {
        let Some((source, _)) = connection_source(&coordinates) else {
            break;
        };
        if shader_id(stage, &source).as_deref() != Some(TRANSFORM_2D_ID) {
            return (primvar_named_by(stage, source), placement);
        }
        let Ok(transform) = stage.prim(source) else {
            break;
        };
        let input = |name: &str| holding_the_value_of(stage, transform.attribute(name));
        let pair = |name: &str, default: [f64; 2]| {
            let value: Option<gf::Vec2f> = input(name).and_then(|held| held.get().ok().flatten());
            value.map_or(default, |value| [value.x, value.y].map(f64::from))
        };
        let made = TexturePlacement::of_a_transform(
            (input("inputs:rotation").as_ref())
                .and_then(number_of)
                .unwrap_or(0.0),
            pair("inputs:scale", [1.0; 2]),
            pair("inputs:translation", [0.0; 2]),
        );
        // The transforms nearer the texture, met first, place what this one gives.
        placement = Some(placement.map_or(made, |nearer| nearer.after(&made)));
        coordinates = transform.attribute("inputs:in");
    }
    (None, placement)
}

/// What a mesh's corners take from the material they are drawn with: the primvars their texture
/// coordinates are read from, and where its normal map is read, which the tangents found for it run
/// along.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct CornersReadFor {
    pub(super) primvar: String,
    pub(super) second_primvar: Option<String>,
    /// Whether the normal map is read at the second set.
    normal_map_at_the_second: bool,
    /// The bits of the placement's `across` and `up`, where the normal map is placed: where it is
    /// moved to turns no tangent.
    normal_map_turned: Option<[u32; 4]>,
}

impl CornersReadFor {
    /// What the corners of a mesh drawn with `material`, or bound to none, take.
    pub(crate) fn of(material: Option<&DrawnMaterial>) -> Self {
        let Some(material) = material else {
            return Self {
                primvar: DEFAULT_TEXTURE_COORDINATES_PRIMVAR.to_owned(),
                second_primvar: None,
                normal_map_at_the_second: false,
                normal_map_turned: None,
            };
        };
        // A MaterialX document draws its own normal map, at the first set as it is.
        let normal_map_read = match &material.shading {
            MaterialShading::MaterialXDocument(_) => TextureCoordinatesRead::default(),
            _ => (material.normal.as_ref())
                .map(|normal| normal.coordinates)
                .unwrap_or_default(),
        };
        let normal_map_turned =
            normal_map_read
                .placement
                .map(|TexturePlacement { across, up, .. }| {
                    [across[0], across[1], up[0], up[1]].map(f32::to_bits)
                });
        Self {
            primvar: material.texture_coordinates_primvar.clone(),
            second_primvar: material.second_texture_coordinates_primvar.clone(),
            normal_map_at_the_second: normal_map_read.of_the_second_set,
            normal_map_turned,
        }
    }

    /// Whether the normal map is placed, which a stage can be driven to change from one drawing to
    /// the next without its geometry changing.
    pub(super) fn turns_with_the_normal_map(&self) -> bool {
        self.normal_map_turned.is_some()
    }

    /// The coordinates the normal map is read at, moved nowhere: of the `first` set's or, where it
    /// reads them, the `second`'s, turned as it turns them.
    pub(super) fn read_by_the_normal_map<'set>(
        &self,
        first: &'set [[f32; 2]],
        second: Option<&'set [[f32; 2]]>,
    ) -> Cow<'set, [[f32; 2]]> {
        let coordinates = second
            .filter(|_| self.normal_map_at_the_second)
            .unwrap_or(first);
        let Some(turned) = self.normal_map_turned else {
            return Cow::Borrowed(coordinates);
        };
        let [a, b, c, d] = turned.map(f32::from_bits);
        let turned = TexturePlacement {
            across: [a, b],
            up: [c, d],
            moved: [0.0; 2],
        };
        coordinates.iter().map(|&st| turned.of(st)).collect()
    }
}

#[cfg(test)]
mod tests;
