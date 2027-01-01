// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each grid of triangles a drawing lays out is, and what its mesh record holds for the
//! shaders because of it.

use super::face_grid::FaceProjection;
use crate::scene_drawing::DrawnMesh;

/// What one drawn grid of triangles is: a mesh of the stage, a head occluder, the grid of a live
/// face, a camera background or a camera card by its number from 0 among `card_paths`, or the
/// caster of a card's shadow.
#[derive(Debug, Clone, Copy)]
pub(super) enum DrawnGridKind {
    Mesh,
    /// A mesh under the instanced object of this index, drawn once for each of its copies in a
    /// draw of its own: its record names the object, from 1, in its skin texel's fourth number.
    Instanced {
        object: usize,
    },
    Occluder,
    /// A face's record holds its projection's lens and depth after each row of its normal
    /// transform, its front plane's offset as its relief, and which way the face looks as its
    /// color, none of which an occluder needs.
    Face {
        projection: FaceProjection,
    },
    Background {
        number: usize,
    },
    Card {
        number: usize,
        relief: f32,
    },
    /// Drawn only into the card shadow atlas, where its record's color holds the card's shadow
    /// strength.
    Shadow {
        number: usize,
        relief: f32,
        strength: f32,
    },
}

/// The kind a mesh record names, in the fourth component of its display color texel, of a
/// surface lit and drawn in the scene: a mesh, a camera card or its shadow's caster.
pub const GRID_KIND_SURFACE: usize = 0;
/// The kind of a camera background, drawn behind everything as tall as the picture.
pub const GRID_KIND_BACKGROUND: usize = 1;
/// The kind of a head occluder, which hides what is behind it and draws no color.
pub const GRID_KIND_OCCLUDER: usize = 2;
/// The kind of the grid of a live face, which the vertex stage lays over the face points wired
/// into Scene Render and which then hides what is behind it as a head occluder does.
pub const GRID_KIND_FACE: usize = 3;

/// The number a mesh record holds in place of an instanced object's for one a draw of the scene draws.
pub(super) const DRAWN_ONCE: f32 = 0.0;

/// The number a hidden mesh's record holds in a drawing of `instanced` instanced objects: a draw of the
/// scene and the rays pass over it as one of an object's, and no object has it.
pub(super) fn number_of_no_object(instanced: usize) -> f32 {
    instanced as f32 + 1.0
}

impl DrawnGridKind {
    /// The card and relief its mesh record holds for the shaders: 0 for a mesh or an occluder, a
    /// card's or background's number from 1, a card's number negated for its shadow's caster, and no card
    /// and the offset of its front plane for a face.
    pub(super) fn card_and_relief(self) -> [f32; 2] {
        match self {
            Self::Mesh | Self::Instanced { .. } | Self::Occluder => [0.0, 0.0],
            Self::Face { projection } => [0.0, projection.front_plane[3]],
            Self::Background { number } => [number as f32 + 1.0, 0.0],
            Self::Card { number, relief } => [number as f32 + 1.0, relief],
            Self::Shadow { number, relief, .. } => [-(number as f32 + 1.0), relief],
        }
    }

    /// Whether it is drawn after the rest, farthest first, over what stands behind it: a mesh
    /// whose material is `mesh_is_see_through`, and a camera card, see-through along its soft
    /// edge, so a card behind another shows through that edge.
    pub(super) fn is_drawn_see_through(self, mesh_is_see_through: bool) -> bool {
        match self {
            Self::Mesh => mesh_is_see_through,
            Self::Card { .. } => true,
            _ => false,
        }
    }

    /// The instanced object its mesh record names for the shaders, from 1, in its skin texel's
    /// fourth number: 0 for a grid drawn once.
    pub(super) fn instanced_number(self) -> f32 {
        match self {
            Self::Instanced { object } => object as f32 + 1.0,
            _ => DRAWN_ONCE,
        }
    }

    /// The kind its mesh record names for the shaders.
    pub(super) fn grid_kind_number(self) -> f32 {
        let kind = match self {
            Self::Background { .. } => GRID_KIND_BACKGROUND,
            Self::Occluder => GRID_KIND_OCCLUDER,
            Self::Face { .. } => GRID_KIND_FACE,
            Self::Mesh | Self::Instanced { .. } | Self::Card { .. } | Self::Shadow { .. } => {
                GRID_KIND_SURFACE
            }
        };
        kind as f32
    }

    /// What its mesh record holds for the shaders after each row of its normal transform: a
    /// face's lens and depth, and 0 for any other grid.
    pub(super) fn after_the_normal_rows(self) -> [f32; 3] {
        match self {
            Self::Face { projection } => projection.lens_and_depth,
            _ => [0.0; 3],
        }
    }

    /// The color its mesh record holds for the shaders: `mesh`'s display color, which way a
    /// face looks, or a card shadow's strength.
    pub(super) fn record_color(self, mesh: &DrawnMesh) -> [f32; 3] {
        match self {
            Self::Face { projection } => {
                let [x, y, z, _] = projection.front_plane;
                [x, y, z]
            }
            Self::Shadow { strength, .. } => [strength, 0.0, 0.0],
            _ => mesh.display_color,
        }
    }

    /// Whether its corners stand in the scene and are framed: a background is spread over the
    /// picture, a shadow's caster is drawn only into the card shadow atlas, an occluder or a
    /// face is never seen, and an instanced mesh stands only where its copies are placed.
    pub(super) fn is_framed(self) -> bool {
        matches!(self, Self::Mesh | Self::Card { .. })
    }
}
