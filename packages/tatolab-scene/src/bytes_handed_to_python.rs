// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a drawing holds, as the bytes a texture or a buffer is filled from, and the names of the
//! meshes in them.

use std::path::PathBuf;

use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::PyDrawingTextures;
use crate::drawing_textures::{DrawingTextures, ShownWhere};
use crate::scene_drawing::TextureTexels;
use crate::scene_drawing::compressed_textures::compressed;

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

/// The first corner of each mesh `textures` lays out, in order, and the mesh's prim path: `None`
/// where `named_before`, the drawing those were last asked of, holds the same.
#[pyfunction]
#[pyo3(signature = (textures, named_before = None))]
fn meshes_laid_out(
    textures: &PyDrawingTextures,
    named_before: Option<&PyDrawingTextures>,
) -> Option<(Vec<u32>, Vec<String>)> {
    let textures = &textures.textures;
    let is_named = named_before.is_some_and(|before| textures.names_its_grids_as(&before.textures));
    (!is_named).then(|| {
        (textures.grids_named())
            .map(|(first_corner, path)| (first_corner as u32, path.to_owned()))
            .unzip()
    })
}

/// An image's blocks across, rows of blocks, and the blocks.
type BlocksForPython<'py> = (u32, u32, Bound<'py, PyBytes>);

/// Each image of `textures` that `indices` name, compressed for a graphics card that samples BC7:
/// `(blocks_across, rows_of_blocks, blocks)`, 16 bytes a block, every mip level's after the level
/// before's; `None` for an image better uploaded as its texels. Compressed over every core of the
/// machine and kept in the folder `kept_in`, which an image compressed before is read from. Raises
/// `IndexError` for an index past the images.
#[pyfunction]
fn compressed_images<'py>(
    python: Python<'py>,
    textures: &PyDrawingTextures,
    indices: Vec<usize>,
    kept_in: PathBuf,
) -> PyResult<Vec<Option<BlocksForPython<'py>>>> {
    let named = indices
        .into_iter()
        .map(|index| textures.image_at(index))
        .collect::<PyResult<Vec<_>>>()?;
    let all = python.detach(|| compressed(&named, &kept_in));
    Ok(all
        .into_iter()
        .map(|image| {
            image.map(|image| {
                let blocks = PyBytes::new(python, &image.blocks);
                (image.blocks_across, image.rows_of_blocks, blocks)
            })
        })
        .collect())
}

/// The box each mesh `textures` lays out fills in its own space, in order, as its pose holds it: the
/// lowest and then the highest corner, three little-endian `float32`s each; a box that is empty, its
/// lowest above its highest, for a mesh with no corners.
#[pyfunction]
fn boxes_laid_out<'py>(python: Python<'py>, textures: &PyDrawingTextures) -> Bound<'py, PyBytes> {
    let boxes: Vec<u8> = (textures.textures.grids_boxes())
        .flat_map(|lies_in| {
            let [lowest, highest]: [[f64; 3]; 2] = [lies_in.min().into(), lies_in.max().into()];
            [lowest, highest].concat()
        })
        .flat_map(|number| (number as f32).to_le_bytes())
        .collect();
    PyBytes::new(python, &boxes)
}

/// Add what this module hands on to `module`.
pub fn add_to(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(boxes_laid_out, module)?)?;
    module.add_function(wrap_pyfunction!(meshes_laid_out, module)?)?;
    module.add_function(wrap_pyfunction!(compressed_images, module)?)
}
