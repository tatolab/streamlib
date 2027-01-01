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
    // MikkTSpace sorts the corners along the mesh's longest side, and panics where every corner is at
    // one place.
    if positions.iter().any(|position| *position != positions[0]) {
        mikktspace::generate_tangents(&mut triangles);
    }
    triangles
        .tangents
        .iter()
        .zip(normals)
        .map(|(&tangent, &normal)| usable_or_perpendicular(tangent, normal))
        .collect()
}

/// `tangent` where it is a direction along the surface, or one at a right angle to `normal` where
/// MikkTSpace found none, as for a triangle whose texture coordinates are all the same: it hands +X
/// back for those, which on a surface facing +X stands straight out of it.
fn usable_or_perpendicular(tangent: [f32; 4], normal: [f32; 3]) -> [f32; 4] {
    let [x, y, z, w] = tangent;
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let length_squared = dot([x, y, z], [x, y, z]);
    let out_of_the_surface = dot([x, y, z], normal).powi(2);
    let is_a_direction = length_squared.is_finite() && length_squared > 1e-12 && w.is_finite();
    if is_a_direction && out_of_the_surface <= 1e-4 * length_squared * dot(normal, normal) {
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
mod tests;
