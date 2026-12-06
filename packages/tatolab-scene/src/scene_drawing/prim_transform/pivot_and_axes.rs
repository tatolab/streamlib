// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a prim's own origin and axes lie in the stage, as an editor draws a gizmo on it.

use openusd::gf::{Mat4d, Vec3d};

/// Where a prim's own origin lies in the stage's space, and where its own X, Y and Z go there,
/// each as long as its transform scales it, so an editor can undo the scale above the prim. An
/// axis its transform scales to nothing points along the stage's own axis of the same name, at
/// unit length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PivotAndAxes {
    pub pivot: Vec3d,
    pub axes: [Vec3d; 3],
}

impl PivotAndAxes {
    /// The pivot and axes of a prim whose transform into the stage's space is `world`.
    pub fn of(world: Mat4d) -> Self {
        let axis = |direction: [f64; 3]| {
            let along = world.transform_dir(direction.into());
            if along.length() > f64::EPSILON {
                along
            } else {
                direction.into()
            }
        };
        Self {
            pivot: world.transform([0.0; 3].into()),
            axes: [
                axis([1.0, 0.0, 0.0]),
                axis([0.0, 1.0, 0.0]),
                axis([0.0, 0.0, 1.0]),
            ],
        }
    }
}
