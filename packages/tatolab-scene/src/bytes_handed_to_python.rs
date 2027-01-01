// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a drawing holds, as the bytes a texture or a buffer is filled from.

use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::drawing_textures::{DrawingTextures, ShownWhere};
use crate::scene_drawing::TextureTexels;

/// Little-endian bytes of `floats`, as vertices and a float texture's texels are uploaded.
pub fn float_bytes<'py>(python: Python<'py>, floats: &[f32]) -> PyResult<Bound<'py, PyBytes>> {
    PyBytes::new_with(python, size_of_val(floats), |bytes| {
        for (written, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(floats) {
            *written = value.to_le_bytes();
        }
        Ok(())
    })
}

/// `texels` as the bytes they are uploaded as, a float's little-endian.
pub fn texels_as_bytes<'py>(python: Python<'py>, texels: &TextureTexels) -> Bound<'py, PyBytes> {
    match texels {
        TextureTexels::Rgba8(rgba) => PyBytes::new(python, rgba),
        TextureTexels::Rgba16Float(halves) => PyBytes::new(
            python,
            &halves
                .iter()
                .flat_map(|half| half.to_le_bytes())
                .collect::<Vec<u8>>(),
        ),
    }
}

/// The vertex each corner of `textures` is drawn as, then those of its simpler meshes, as an index
/// buffer holds them.
pub fn vertices_of_all_corners<'py>(
    python: Python<'py>,
    textures: &DrawingTextures,
) -> PyResult<Bound<'py, PyBytes>> {
    let vertices = &textures.vertices;
    let of_the_meshes = &vertices.vertex_of_each_corner;
    let of_the_simpler = &vertices.simpler.vertices;
    PyBytes::new_with(
        python,
        size_of_val(&**of_the_meshes) + size_of_val(&**of_the_simpler),
        |bytes| {
            let indices = of_the_meshes.iter().chain(of_the_simpler);
            for (written, index) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(indices) {
                *written = index.to_le_bytes();
            }
            Ok(())
        },
    )
}

/// The simpler meshes of `textures`, as its `simpler_meshes` says.
fn simpler_meshes_bytes(textures: &DrawingTextures) -> Vec<u8> {
    let vertices = &textures.vertices;
    (vertices.simpler.meshes.iter())
        .flat_map(|simpler| {
            [
                simpler.first_corner as f64,
                (vertices.corner_count() + simpler.corners.start) as f64,
                simpler.corners.len() as f64,
                f64::from(simpler.off),
            ]
        })
        .flat_map(f64::to_le_bytes)
        .collect()
}

/// Where each mesh `textures` lays out is shown, as its `meshes_shown` says.
pub fn meshes_shown_bytes<'py>(
    python: Python<'py>,
    textures: &DrawingTextures,
) -> [Bound<'py, PyBytes>; 5] {
    let [mut first_corners, mut shown, mut boxes, mut poses] = [const { Vec::new() }; 4];
    for (first_corner, shown_where, pose, shown_in) in textures.grids_shown() {
        poses.extend(pose.to_le_bytes());
        first_corners.extend((first_corner as u32).to_le_bytes());
        shown.push(match shown_where {
            ShownWhere::InItsBox => 0,
            ShownWhere::Anywhere => 1,
            ShownWhere::Nowhere => 2,
        });
        boxes.extend(shown_in.iter().flat_map(|number| number.to_le_bytes()));
    }
    let simpler = simpler_meshes_bytes(textures);
    [first_corners, shown, boxes, poses, simpler].map(|bytes| PyBytes::new(python, &bytes))
}
