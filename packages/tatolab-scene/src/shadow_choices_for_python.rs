// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the shadows of a picture are chosen by, as `tatolab.scene._native` hands it to Python: how
//! much each light counts for among a scene's meshes, and which meshes each tile of the shadow atlas
//! sees.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::PyDrawingTextures;
use crate::bytes_handed_to_python::float_bytes;

/// The texels of a tile's view, four numbers each.
const TEXELS_PER_TILE: usize = 6;
/// The bytes of a tile's view.
const BYTES_PER_TILE: usize = TEXELS_PER_TILE * 4 * size_of::<f32>();

/// `bytes` as rows of little-endian `f64`s, or the `ValueError` naming them as `what`.
fn rows_of<const COLUMNS: usize>(bytes: &[u8], what: &str) -> PyResult<Vec<[f64; COLUMNS]>> {
    let (numbers, left_over) = bytes.as_chunks::<{ size_of::<f64>() }>();
    if !left_over.is_empty() || !numbers.len().is_multiple_of(COLUMNS) {
        return Err(PyValueError::new_err(format!(
            "{what} are {} bytes, not rows of {COLUMNS} float64s",
            bytes.len()
        )));
    }
    let row_of = |row: &[[u8; 8]]| std::array::from_fn(|column| f64::from_le_bytes(row[column]));
    Ok(numbers.chunks_exact(COLUMNS).map(row_of).collect())
}

/// Where each mesh the bounds of `textures` take in stands, at most `most` of them, picked evenly from
/// more, as four little-endian `float32`s: the middle of its box in the stage's space, and half the
/// box's diagonal.
#[pyfunction]
fn mesh_spheres<'py>(
    python: Python<'py>,
    textures: &PyDrawingTextures,
    most: usize,
) -> PyResult<Bound<'py, PyBytes>> {
    float_bytes(python, textures.textures.mesh_spheres(most).as_flattened())
}

/// The light each of `lights`, a place and a power of four `float64`s, and then each of `suns`, which
/// reach every mesh alike, sends each of `meshes`, a middle and half a size of four `float64`s, as a
/// share of what the brightest there sends it: its mean over the meshes, and its most. A light sends
/// its power over its distance squared, no nearer than half a mesh's own size.
#[pyfunction]
fn shares_of_the_brightest(
    lights: &[u8],
    suns: Vec<f64>,
    meshes: &[u8],
) -> PyResult<(Vec<f64>, Vec<f64>)> {
    let (lights, meshes) = (
        rows_of::<4>(lights, "the lights")?,
        rows_of::<4>(meshes, "the meshes")?,
    );
    let count = lights.len() + suns.len();
    let (mut shares, mut most) = (vec![0.0; count], vec![0.0; count]);
    let mut reaching = [vec![0.0; lights.len()], suns].concat();
    for [x, y, z, half_a_size] in &meshes {
        let no_nearer = (0.5 * half_a_size).max(1e-3).powi(2);
        for (reaches, [light_x, light_y, light_z, power]) in reaching.iter_mut().zip(&lights) {
            let [x, y, z] = [x - light_x, y - light_y, z - light_z];
            *reaches = power / (x * x + y * y + z * z).max(no_nearer);
        }
        let brightest = reaching.iter().copied().fold(1e-30, f64::max);
        for ((reaches, share), most) in reaching.iter().zip(&mut shares).zip(&mut most) {
            let of_the_brightest = reaches / brightest;
            *share += of_the_brightest;
            *most = of_the_brightest.max(*most);
        }
    }
    let meshes = meshes.len().max(1) as f64;
    shares.iter_mut().for_each(|share| *share /= meshes);
    Ok((shares, most))
}

/// A plane bounding what a tile sees, a point on its inner side where the plane times it is not
/// negative.
struct Plane {
    normal: [f64; 3],
    /// How far each half width of a box reaches to the inner side.
    widens: [f64; 3],
    at_the_origin: f64,
}

impl Plane {
    fn of([x, y, z, at_the_origin]: [f64; 4]) -> Self {
        Self {
            normal: [x, y, z],
            widens: [x.abs(), y.abs(), z.abs()],
            at_the_origin,
        }
    }

    /// How far to the inner side `a_box`, a middle and half its widths, reaches.
    fn reached_by(&self, a_box: &[f64; 6]) -> f64 {
        self.of_the_middle(a_box) + self.widened_by(a_box)
    }

    fn of_the_middle(&self, [x, y, z, ..]: &[f64; 6]) -> f64 {
        let [of_x, of_y, of_z] = self.normal;
        x * of_x + y * of_y + z * of_z + self.at_the_origin
    }

    fn widened_by(&self, [.., wide, high, deep]: &[f64; 6]) -> f64 {
        let [of_x, of_y, of_z] = self.widens;
        wide * of_x + high * of_y + deep * of_z
    }
}

/// What a tile of the shadow atlas sees, and how small a mesh it draws.
struct TileView {
    /// Its four sides.
    sides: [Plane; 4],
    /// What lies ahead of the light.
    ahead: Plane,
    /// Its own axes, and how far ahead along them.
    across: Plane,
    up: Plane,
    far: Plane,
    is_a_perspective: bool,
    /// The least share of how far ahead it is that a mesh reaches across to be drawn, 0 for any.
    least_across: f64,
}

impl TileView {
    /// The view of `texels`, as a tile's are laid out: across, up, depth, far, ahead and what it is.
    fn of(texels: &[u8; BYTES_PER_TILE], least_across: f64) -> Self {
        let (numbers, _) = texels.as_chunks::<4>();
        let texel = |at: usize| -> [f32; 4] {
            std::array::from_fn(|column| f32::from_le_bytes(numbers[at * 4 + column]))
        };
        let plane = |texel: [f32; 4]| Plane::of(texel.map(f64::from));
        let [across, up, far] = [0, 1, 3].map(texel);
        let side = |of_the_side: [f32; 4], way: f32| {
            plane(std::array::from_fn(|column| {
                far[column] + way * of_the_side[column]
            }))
        };
        Self {
            sides: [
                side(across, 1.0),
                side(across, -1.0),
                side(up, 1.0),
                side(up, -1.0),
            ],
            ahead: plane(texel(4)),
            across: plane(across),
            up: plane(up),
            far: plane(far),
            is_a_perspective: texel(5)[1] > 0.5,
            least_across,
        }
    }

    /// Whether it sees `a_box`, and whether it would were its view `wider`, a share of how far ahead the
    /// box reaches. A box that is no number is taken as seen.
    fn sees(&self, a_box: &[f64; 6], wider: f64) -> [bool; 2] {
        let ahead = self.ahead.reached_by(a_box);
        if ahead < 0.0 {
            return [false; 2];
        }
        // A view whose sides run along each other widens by a share of itself instead.
        let wider = wider * if self.is_a_perspective { ahead } else { 1.0 };
        let mut sees = true;
        for side in &self.sides {
            let reaches = side.reached_by(a_box);
            if reaches + wider < 0.0 {
                return [false; 2];
            }
            sees &= !(reaches < 0.0);
        }
        let across = (self.across.widened_by(a_box)).max(self.up.widened_by(a_box));
        let is_too_small = across < self.least_across * self.far.of_the_middle(a_box);
        [sees && !is_too_small, !is_too_small]
    }
}

/// Whether the view of each of `tiles`, its texels' `float32`s, sees each mesh, and whether it would
/// were it `wider`, a share of how far ahead of the light the mesh is: a byte a mesh, tile by tile, 1
/// for the one and 2 for the other added up. `boxes` holds the middle of each mesh's box and half its
/// widths, `float64`s, and `shown` where it is shown, as `meshes_shown` tells both. A mesh that reaches
/// across less than `least_across` of how far ahead it is, each tile's own, is not seen.
#[pyfunction]
fn meshes_tiles_see<'py>(
    python: Python<'py>,
    tiles: &[u8],
    least_across: Vec<f64>,
    boxes: &[u8],
    shown: &[u8],
    wider: f64,
) -> PyResult<Bound<'py, PyBytes>> {
    let boxes = rows_of::<6>(boxes, "the boxes")?;
    let (tiles, left_over) = tiles.as_chunks::<BYTES_PER_TILE>();
    if !left_over.is_empty() || tiles.len() != least_across.len() || boxes.len() != shown.len() {
        return Err(PyValueError::new_err(format!(
            "{} tiles with {} bytes left over take {} least sizes, and {} boxes are shown {} ways",
            tiles.len(),
            left_over.len(),
            least_across.len(),
            boxes.len(),
            shown.len()
        )));
    }
    PyBytes::new_with(python, tiles.len() * boxes.len(), |seen| {
        let of_each_tile = seen.chunks_exact_mut(boxes.len().max(1));
        for ((seen, texels), least_across) in of_each_tile.zip(tiles).zip(&least_across) {
            let view = TileView::of(texels, *least_across);
            for ((seen, a_box), shown) in seen.iter_mut().zip(&boxes).zip(shown) {
                let [sees, beside] = match shown {
                    0 => view.sees(a_box, wider),
                    1 => [true; 2],
                    _ => [false; 2],
                };
                *seen = u8::from(sees) | u8::from(beside) << 1;
            }
        }
        Ok(())
    })
}

/// Adds what this module hands Python to `module`.
pub fn add_to(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(mesh_spheres, module)?)?;
    module.add_function(wrap_pyfunction!(shares_of_the_brightest, module)?)?;
    module.add_function(wrap_pyfunction!(meshes_tiles_see, module)?)
}
