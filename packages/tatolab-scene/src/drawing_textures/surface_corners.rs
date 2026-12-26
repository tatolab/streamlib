// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The corners of the meshes a drawing draws through one material, by how each is drawn.

use std::ops::Range;

use super::SeeThroughCorners;

/// The corners of every mesh drawn through one material.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SurfaceCorners {
    /// Each opaque mesh's corners, in the order the meshes are laid out.
    pub opaque: Vec<Range<usize>>,
    /// Each see-through mesh's corners and where it stands, in the order they are laid out.
    pub see_through: Vec<SeeThroughCorners>,
    /// Each mesh of an instanced object, drawn once for each of the object's copies.
    pub copied: Vec<CopiedCorners>,
}

/// The corners of a mesh drawn once for each copy of the instanced object it is of.
#[derive(Debug, Clone, PartialEq)]
pub struct CopiedCorners {
    /// The object, in the order the drawing names its instanced objects.
    pub object: usize,
    /// The mesh's corners in the vertices.
    pub corners: Range<usize>,
    /// Whether the mesh's material blends it over what is behind it.
    pub see_through: bool,
}

/// How the corners of one mesh are drawn.
pub(super) enum CornersDrawn {
    /// Over nothing: the mesh hides what is behind it.
    Opaque(Range<usize>),
    /// Laid over what is behind it.
    SeeThrough(SeeThroughCorners),
    /// Once for each copy of an instanced object.
    Copied(CopiedCorners),
}

impl SurfaceCorners {
    pub(super) fn note(&mut self, drawn: CornersDrawn) {
        match drawn {
            CornersDrawn::Opaque(corners) => self.opaque.push(corners),
            CornersDrawn::SeeThrough(corners) => self.see_through.push(corners),
            CornersDrawn::Copied(corners) => self.copied.push(corners),
        }
    }
}
