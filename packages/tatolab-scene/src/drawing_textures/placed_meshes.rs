// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each mesh of a drawing by its index, as an editor names the mesh a pick pass drew at a point,
//! and where its pivot and axes lie, as an editor draws a gizmo on it.

use openusd::gf::{Mat4d, Vec3d};

/// A mesh's prim path and where it is placed in the stage.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedMesh {
    pub path: String,
    /// The transform that takes its corners into the stage's space.
    pub world: Mat4d,
}

/// Where a mesh's own origin lies in the stage's space, and where its own X, Y and Z go there,
/// each as long as its transform scales it, so an editor can undo the scale above the mesh. An
/// axis its transform scales to nothing points along the stage's own axis of the same name, at
/// unit length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PivotAndAxes {
    pub pivot: Vec3d,
    pub axes: [Vec3d; 3],
}

impl PlacedMesh {
    pub fn pivot_and_axes(&self) -> PivotAndAxes {
        let axis = |direction: [f64; 3]| {
            let along = self.world.transform_dir(direction.into());
            if along.length() > f64::EPSILON {
                along
            } else {
                direction.into()
            }
        };
        PivotAndAxes {
            pivot: self.world.transform([0.0; 3].into()),
            axes: [
                axis([1.0, 0.0, 0.0]),
                axis([0.0, 1.0, 0.0]),
                axis([0.0, 0.0, 1.0]),
            ],
        }
    }
}
