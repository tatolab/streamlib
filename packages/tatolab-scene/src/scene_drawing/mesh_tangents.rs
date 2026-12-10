// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The tangent of each corner of a mesh's triangles: the way its texture's `s` runs across the
//! surface, and in its fourth number which way `t` runs, as a normal map reads them. A mesh that
//! authors none takes MikkTSpace's, as Blender and every glTF tool generate them, so a normal map
//! baked by any of them bends light here the way it was baked.

use std::sync::Arc;

/// Each corner's tangent: its `xyz` the way `s` runs across the surface, at a right angle to the
/// corner's normal, and its `w` `1` where `t` runs along the normal crossed with it and `-1`
/// where it runs the other way. `positions`, `normals` and `texture_coordinates` hold three
/// corners a triangle; a corner whose triangle maps no area of its texture takes a tangent at a
/// right angle to its normal. Only the whole triangles all three hold are read.
pub fn generated_tangents(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    texture_coordinates: &[[f32; 2]],
) -> Arc<[[f32; 4]]> {
    let corners = positions
        .len()
        .min(normals.len())
        .min(texture_coordinates.len())
        / 3
        * 3;
    let (positions, normals, texture_coordinates) = (
        &positions[..corners],
        &normals[..corners],
        &texture_coordinates[..corners],
    );
    let mut triangles = Triangles {
        positions,
        normals,
        texture_coordinates,
        tangents: vec![[0.0; 4]; positions.len()],
    };
    mikktspace::generate_tangents(&mut triangles);
    triangles
        .tangents
        .iter()
        .zip(normals)
        .map(|(&tangent, &normal)| usable_or_perpendicular(tangent, normal))
        .collect()
}

/// `tangent` where it is a direction, or one at a right angle to `normal` where MikkTSpace
/// found none, as for a triangle whose texture coordinates are all the same.
fn usable_or_perpendicular(tangent: [f32; 4], normal: [f32; 3]) -> [f32; 4] {
    let [x, y, z, w] = tangent;
    let length_squared = x * x + y * y + z * z;
    if length_squared.is_finite() && length_squared > 1e-12 && w.is_finite() {
        return [x, y, z, if w < 0.0 { -1.0 } else { 1.0 }];
    }
    tangent_perpendicular_to(normal)
}

/// A tangent at a right angle to `normal`, for a surface that maps no texture: `normal` crossed
/// with +X, or with +Y where it lies nearly along X.
pub fn tangent_perpendicular_to(normal: [f32; 3]) -> [f32; 4] {
    let [nx, ny, nz] = normal;
    let [px, py, pz] = if nx.abs() < 0.9 {
        [0.0, nz, -ny]
    } else {
        [-nz, 0.0, nx]
    };
    let length = (px * px + py * py + pz * pz).sqrt();
    if length < f32::EPSILON {
        return [1.0, 0.0, 0.0, 1.0];
    }
    [px / length, py / length, pz / length, 1.0]
}

/// A mesh's triangles as MikkTSpace reads them, three corners a face, and the tangents it writes.
struct Triangles<'a> {
    positions: &'a [[f32; 3]],
    normals: &'a [[f32; 3]],
    texture_coordinates: &'a [[f32; 2]],
    tangents: Vec<[f32; 4]>,
}

impl mikktspace::Geometry for Triangles<'_> {
    fn num_faces(&self) -> usize {
        self.positions.len() / 3
    }

    fn num_vertices_of_face(&self, _face: usize) -> usize {
        3
    }

    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.positions[face * 3 + vert]
    }

    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.normals[face * 3 + vert]
    }

    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        self.texture_coordinates[face * 3 + vert]
    }

    fn set_tangent_encoded(&mut self, tangent: [f32; 4], face: usize, vert: usize) {
        self.tangents[face * 3 + vert] = tangent;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two triangles of a unit square in the XY plane facing +Z, three corners each.
    struct Square {
        positions: Vec<[f32; 3]>,
        normals: Vec<[f32; 3]>,
        texture_coordinates: Vec<[f32; 2]>,
    }

    /// The square with `s` along +X and `t` along +Y, or along -Y where `t_runs_up` is false.
    fn square(t_runs_up: bool) -> Square {
        let corners = [
            [0.0, 0.0],
            [1.0, 0.0],
            [1.0, 1.0],
            [0.0, 0.0],
            [1.0, 1.0],
            [0.0, 1.0],
        ];
        Square {
            positions: corners.iter().map(|&[x, y]| [x, y, 0.0]).collect(),
            normals: vec![[0.0, 0.0, 1.0]; 6],
            texture_coordinates: corners
                .iter()
                .map(|&[s, t]| [s, if t_runs_up { t } else { 1.0 - t }])
                .collect(),
        }
    }

    fn tangents_of(square: &Square) -> Arc<[[f32; 4]]> {
        generated_tangents(
            &square.positions,
            &square.normals,
            &square.texture_coordinates,
        )
    }

    #[test]
    fn a_tangent_runs_the_way_s_does_and_its_sign_says_which_way_t_runs() {
        for tangent in tangents_of(&square(true)).iter() {
            assert!(
                (tangent[0] - 1.0).abs() < 1e-5
                    && tangent[1].abs() < 1e-5
                    && tangent[2].abs() < 1e-5,
                "{tangent:?}"
            );
            assert_eq!(
                tangent[3], 1.0,
                "t runs along the normal crossed with the tangent, +Y"
            );
        }
        for tangent in tangents_of(&square(false)).iter() {
            assert_eq!(tangent[3], -1.0, "a mirrored t runs the other way");
        }
    }

    #[test]
    fn a_triangle_mapping_no_area_of_its_texture_takes_a_tangent_at_a_right_angle_to_its_normal() {
        let unmapped = Square {
            texture_coordinates: vec![[0.0, 0.0]; 6],
            ..square(true)
        };
        for tangent in tangents_of(&unmapped).iter() {
            let [x, y, z, w] = *tangent;
            assert!(
                ((x * x + y * y + z * z).sqrt() - 1.0).abs() < 1e-5,
                "{tangent:?}"
            );
            assert!(z.abs() < 1e-5, "at a right angle to +Z: {tangent:?}");
            assert!(w == 1.0 || w == -1.0);
        }
    }
}
