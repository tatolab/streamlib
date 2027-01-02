// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A drawing whose meshes, lights and cameras only moved, and whose skeletons and blend shapes were
//! only posed, made from the one before without laying the stage out again: each moved mesh's
//! records take its new transforms, its joints' and its blend shapes' weights, and the bounds and
//! the see-through meshes' middles, the Preview Surface copies included, follow it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use openusd::gf::{Mat4d, Range3d, Vec3d};

use super::drawn_grid_kind::{DRAWN_ONCE, number_of_no_object};
use super::glow_a_light_stands_on::GlowToStandOn;
use super::light_records::{
    FIRST_PLACED_LIGHT_TEXEL, PLACED_LIGHT_TEXELS, TEXELS_PER_LIGHT, kind_named,
    placed_light_texels,
};
use super::posed_meshes::{PoseHeld, write_the_pose};
use super::{DrawingTextures, TEXELS_PER_MESH, TRANSFORM_TEXELS, transform_texels};
use crate::scene_drawing::lights_and_camera::LENS_ATTRIBUTES;
use crate::scene_drawing::{DrawnLight, is_at_or_under};

/// How a light shines now.
#[derive(Debug, Clone, PartialEq)]
pub struct LightShining {
    /// The light but for its image, which is not read: `texture` is `None`.
    pub light: DrawnLight,
    pub is_hidden: bool,
}

/// How each of some lights shines now, by its path.
pub type LightsShining = HashMap<String, LightShining>;

/// What of a drawing moved, each by its prim's path.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrimsMoved {
    /// The world transform of each mesh, light and camera, a skinned mesh's being its skeleton's.
    pub worlds: HashMap<String, Mat4d>,
    /// The transform each joint of a skinned mesh takes its points by.
    pub joints: HashMap<String, Vec<Mat4d>>,
    /// The weight of each blend shape of a mesh.
    pub weights: HashMap<String, Vec<f32>>,
    /// Each of `LENS_ATTRIBUTES` of a camera.
    pub lenses: HashMap<String, [f32; LENS_ATTRIBUTES.len()]>,
    /// Whether each mesh and light is hidden.
    pub hidden: HashMap<String, bool>,
    /// Each light that shines otherwise.
    pub shining: LightsShining,
}

/// Where a draw of the scene shows a mesh record's grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShownWhere {
    /// Nowhere outside the box its corners fill as it is posed, reached beyond by its heights.
    InItsBox,
    /// Where its shader places it: a card, a background, a face or a head occluder.
    Anywhere,
    /// Nowhere: an instanced object's mesh, which the draws of its copies show.
    Nowhere,
}

/// Where one mesh record's grid stands, as a drawing places it again when its mesh moves.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedRecord {
    /// The world transform its records hold.
    pub world: Mat4d,
    /// A box its corners fill in its own space, or lie within for a mesh a skin or blend shapes
    /// move, as they pose it; empty for a grid with none.
    pub local_bounds: Range3d,
    /// The number of the pose its skin and blend shapes hold it in, which another pose has another
    /// of; 0 for a mesh with neither.
    pub pose: u64,
    /// How far beyond its corners its material's heights reach, in the stage's units.
    pub heights_reach: f64,
    /// Whether its material has heights that move it, or would were it smaller: how finely it is
    /// divided for them goes by its size.
    pub has_heights: bool,
    /// Whether the drawing's bounds take it in.
    pub framed: bool,
    /// Whether its world transform is its mesh prim's own, or its skeleton's for a skinned mesh,
    /// which a move of that prim sets alone: false for a camera card, a background, a face or an
    /// instanced object's mesh, which a drawing of the stage places.
    pub moves_with_its_prim: bool,
    /// Where a draw of the scene shows it while it is not hidden.
    pub shown: ShownWhere,
    /// Whether it was hidden since it was laid out: its record leaves it to the draws of an instanced
    /// object's copies, none of which draws its corners.
    pub is_hidden: bool,
    /// Its index among the see-through meshes, for one drawn see-through.
    pub see_through: Option<usize>,
    /// How it glows, which a light laid over it stands in for; `None` where it does not.
    pub glow: Option<GlowToStandOn>,
}

/// The texel of a mesh's record that ends in the number of the instanced object it is of, from 1, or
/// 0 for one a draw of the scene draws.
const TEXEL_OF_THE_INSTANCED_OBJECT: usize = 10;

/// How much of its size a move may take from a mesh or give it and leave it as large.
const AS_LARGE_WITHIN: f64 = 1e-6;

/// Whether what is placed at `one` is as large along each of its axes as at `other`.
fn is_as_large(one: &Mat4d, other: &Mat4d) -> bool {
    let along = |world: &Mat4d, axis: usize| {
        let at = |column: usize| world[(axis, column)];
        at(0).hypot(at(1)).hypot(at(2))
    };
    (0..3).all(|axis| {
        let (one, other) = (along(one, axis), along(other, axis));
        (one - other).abs() <= AS_LARGE_WITHIN * one.max(other)
    })
}

impl PlacedRecord {
    /// The box its corners fill in the stage's space, or `None` for a grid with none, or a hidden one.
    fn placed_bounds(&self) -> Option<Range3d> {
        (!self.local_bounds.is_empty() && !self.is_hidden)
            .then(|| self.local_bounds.transformed(self.world))
    }

    /// What it adds to the drawing's bounds: its placed box where the bounds take it in, else
    /// nothing.
    pub(super) fn framed_bounds(&self) -> Range3d {
        self.placed_bounds()
            .filter(|_| self.framed)
            .map_or(Range3d::EMPTY, |placed| self.reached_beyond(placed))
    }

    /// `placed`, its placed box, as far as its heights reach beyond it.
    fn reached_beyond(&self, placed: Range3d) -> Range3d {
        let reach = Vec3d::from([self.heights_reach; 3]);
        Range3d::new(placed.min() - reach, placed.max() + reach)
    }

    /// The middle of the box nothing of it is shown outside of, and half its widths; `None` for
    /// one shown anywhere or nowhere.
    fn box_shown_in(&self) -> Option<[f64; 6]> {
        let placed = self
            .placed_bounds()
            .filter(|_| self.shown == ShownWhere::InItsBox)
            .map(|placed| self.reached_beyond(placed))?;
        let [x, y, z]: [f64; 3] = placed.midpoint().into();
        let [wide, high, deep]: [f64; 3] = placed.size().into();
        Some([x, y, z, wide / 2.0, high / 2.0, deep / 2.0])
    }

    /// The middle of its placed box, which orders the see-through meshes.
    pub(super) fn middle(&self) -> [f64; 3] {
        self.placed_bounds()
            .map_or([0.0; 3], |placed| placed.midpoint().into())
    }
}

/// The index of each record of each mesh of `mesh_paths`, in order, by its path.
pub(super) fn records_by_path(mesh_paths: &[String]) -> HashMap<String, Vec<usize>> {
    let mut records: HashMap<String, Vec<usize>> = HashMap::with_capacity(mesh_paths.len());
    for (record, path) in mesh_paths.iter().enumerate() {
        records.entry(path.clone()).or_default().push(record);
    }
    records
}

impl DrawingTextures {
    /// The path of each light hidden since it was laid out.
    pub fn hidden_lights(&self) -> Vec<String> {
        (self.lights.iter().zip(&self.placed_lights))
            .filter(|(_, placed)| placed.is_hidden)
            .map(|((path, _), _)| path.clone())
            .collect()
    }

    /// Whether `hidden` has any mesh or light shown that this holds no record of, though there is
    /// something of it to draw: one hidden as this was laid out.
    fn lacks_any_shown(&self, hidden: &HashMap<String, bool>) -> bool {
        if hidden.is_empty() {
            return false;
        }
        let lights = self.lights.iter().map(|(path, _)| path);
        let held: HashSet<&String> = (self.mesh_paths.iter().chain(lights))
            .chain(&*self.drawn_as_nothing)
            .collect();
        (hidden.iter()).any(|(path, is_hidden)| !is_hidden && !held.contains(path))
    }

    /// Whether `shining` has a light shown that this holds no record of.
    fn lacks_any_that_shines(&self, shining: &LightsShining) -> bool {
        (shining.iter()).any(|(path, light)| {
            !light.is_hidden && !self.lights.iter().any(|(held, _)| held == path)
        })
    }

    /// Each instanced object's prim, its meshes' first corner and how many they have, in
    /// `instanced`'s order.
    pub fn instanced_corners(&self) -> Vec<(String, usize, usize)> {
        self.instanced
            .iter()
            .map(|(prim, corners)| (prim.clone(), corners.start, corners.len()))
            .collect()
    }

    /// The box each instanced object's meshes fill together where the object itself stands, in
    /// `instanced`'s order; `None` for one with no corners.
    pub fn instanced_boxes(&self) -> Vec<Option<Range3d>> {
        self.instanced
            .iter()
            .map(|(prim, _)| {
                let filled = self
                    .mesh_paths
                    .iter()
                    .zip(&self.placed_records)
                    .filter(|(path, _)| is_at_or_under(path, prim))
                    .filter_map(|(_, placed)| placed.placed_bounds())
                    .fold(Range3d::EMPTY, |filled, placed| filled.union(placed));
                (!filled.is_empty()).then_some(filled)
            })
            .collect()
    }

    /// Each mesh record's grid with corners, in the order they are laid out: its first corner,
    /// where a draw of the scene shows it, the number of its pose, and the middle and half the widths of the box it is
    /// shown in, zeros for one shown anywhere or nowhere.
    pub fn grids_shown(&self) -> impl Iterator<Item = (usize, ShownWhere, u64, [f64; 6])> {
        (self.vertices.grids.iter().zip(&self.placed_records))
            .filter(|(grid, _)| !grid.corners.is_empty())
            .map(|(grid, placed)| {
                let (shown, shown_in) = match placed.box_shown_in() {
                    Some(shown_in) => (ShownWhere::InItsBox, shown_in),
                    None if placed.is_hidden || placed.shown == ShownWhere::Nowhere => {
                        (ShownWhere::Nowhere, [0.0; 6])
                    }
                    None => (ShownWhere::Anywhere, [0.0; 6]),
                };
                (grid.corners.start, shown, placed.pose, shown_in)
            })
    }

    /// The first corner and the prim path of each mesh record's grid with corners, in the order they
    /// are laid out.
    pub fn grids_named(&self) -> impl Iterator<Item = (usize, &str)> {
        (self.vertices.grids.iter().zip(&*self.mesh_paths))
            .filter(|(grid, _)| !grid.corners.is_empty())
            .map(|(grid, path)| (grid.corners.start, path.as_str()))
    }

    /// The box each grid that has corners fills in its own space, in order, as its pose holds it.
    pub fn grids_boxes(&self) -> impl Iterator<Item = &Range3d> {
        (self.vertices.grids.iter().zip(&self.placed_records))
            .filter(|(grid, _)| !grid.corners.is_empty())
            .map(|(_, placed)| &placed.local_bounds)
    }

    /// Whether `other` lays out the same grids under the same names.
    pub fn names_its_grids_as(&self, other: &Self) -> bool {
        let share_both = Arc::ptr_eq(&self.vertices, &other.vertices)
            && Arc::ptr_eq(&self.mesh_paths, &other.mesh_paths);
        share_both || self.grids_named().eq(other.grids_named())
    }

    /// The middle of the box of each mesh the bounds take in, in the stage's space, and half the
    /// box's diagonal: of `most` at most, picked evenly from more.
    pub fn mesh_spheres(&self, most: usize) -> Vec<[f32; 4]> {
        let takes_in = |placed: &&PlacedRecord| {
            placed.framed && !placed.is_hidden && !placed.local_bounds.is_empty()
        };
        let count = self.placed_records.iter().filter(takes_in).count();
        (self.placed_records.iter().filter(takes_in))
            .step_by(count.div_ceil(most.max(1)).max(1))
            .map(|placed| {
                let placed = placed.framed_bounds();
                let middle: [f64; 3] = placed.midpoint().into();
                let [x, y, z] = middle.map(|along| along as f32);
                [x, y, z, (placed.size().length() / 2.0) as f32]
            })
            .collect()
    }

    /// This drawing with each mesh, light and camera `prims` moves at its world transform there, and
    /// each mesh in the pose, each camera with the lens and each light shining as there: its records' transforms, joints and weights, the bounds and the
    /// see-through middles as a drawing of the stage lays them out. `None` where a record of one of those meshes does
    /// not move with its prim alone, one of those lights is scaled, one that shines otherwise is of another kind, one shown has no record, no light is left showing, or what a face anchor holds
    /// moves with a camera.
    pub fn with_prims_moved(&self, prims: &PrimsMoved) -> Option<Self> {
        let PrimsMoved {
            worlds,
            joints,
            weights,
            lenses,
            hidden,
            shining,
        } = prims;
        if self.mesh_paths.len() != self.placed_records.len() {
            return None;
        }
        let mut moved = self.clone();
        for (index, camera) in moved.cameras.iter_mut().enumerate() {
            let (world, lens) = (worlds.get(&camera.path), lenses.get(&camera.path));
            // What a face anchor holds stands where the first camera sees the face.
            if index == 0 && self.holds_a_face_anchor && (world.is_some() || lens.is_some()) {
                return None;
            }
            if let Some(world) = world {
                camera.world = *world;
            }
            if let Some(lens) = lens {
                [camera.focal_length, camera.f_stop, camera.focus_distance] = *lens;
            }
        }
        let (records, _) = moved.records.texels.as_chunks_mut::<4>();
        for (index, ((path, kind), placed)) in
            (self.lights.iter().zip(&mut moved.placed_lights)).enumerate()
        {
            let first = self.first_light_texel + index * TEXELS_PER_LIGHT;
            if let Some(world) = worlds.get(path) {
                if !is_as_large(&placed.world, world) {
                    return None;
                }
                placed.world = *world;
                let first = first + FIRST_PLACED_LIGHT_TEXEL;
                let written = records.get_mut(first..first + PLACED_LIGHT_TEXELS)?;
                let beside = std::array::from_fn(|texel| written[texel][3]);
                written.copy_from_slice(&placed_light_texels(placed, beside));
            }
            if let Some(&is_hidden) = hidden.get(path) {
                let record = records.get_mut(first..)?.first_chunk_mut()?;
                placed.hide_or_show(is_hidden, record);
            }
            if let Some(LightShining { light, is_hidden }) = shining.get(path) {
                if kind_named(light) != *kind {
                    return None;
                }
                let record = records.get_mut(first..)?.first_chunk_mut()?;
                placed.shine_as(light, *is_hidden, record);
            }
        }
        if self.lacks_any_shown(hidden) || self.lacks_any_that_shines(shining) {
            return None;
        }
        // Where no light is left a layout lights the scene otherwise.
        if !(hidden.is_empty() && shining.is_empty())
            && !moved.placed_lights.is_empty()
            && moved.placed_lights.iter().all(|light| light.is_hidden)
        {
            return None;
        }
        // Found by the prims that move: a large scene has thousands of records and few of them move.
        let paths: HashSet<&String> = (worlds.keys())
            .chain(weights.keys())
            .chain(joints.keys())
            .chain(hidden.keys())
            .collect();
        let records_moved = paths
            .into_iter()
            .filter_map(|path| Some((path, self.records_of_meshes.get(path)?)))
            .flat_map(|(path, of_the_mesh)| of_the_mesh.iter().map(move |record| (path, *record)));
        for (path, record) in records_moved {
            let placed = moved.placed_records.get_mut(record)?;
            let first = record * TEXELS_PER_MESH;
            let (world, is_hidden) = (worlds.get(path), hidden.get(path));
            if (world.is_some() || is_hidden.is_some()) && !placed.moves_with_its_prim {
                return None;
            }
            if let Some(&is_hidden) = is_hidden {
                placed.is_hidden = is_hidden;
                records.get_mut(first + TEXEL_OF_THE_INSTANCED_OBJECT)?[3] = if is_hidden {
                    number_of_no_object(self.instanced.len())
                } else {
                    DRAWN_ONCE
                };
            }
            if let Some(world) = world {
                if placed.has_heights && !is_as_large(&placed.world, world) {
                    return None;
                }
                placed.world = *world;
                let written = records.get_mut(first..first + TRANSFORM_TEXELS)?;
                let after_the_normal_rows = std::array::from_fn(|row| written[4 + row][3]);
                written.copy_from_slice(&transform_texels(world, after_the_normal_rows));
            }
            let (joints, weights) = (joints.get(path), weights.get(path));
            if (joints.is_some() || weights.is_some())
                && let Some(grid) = self.vertices.grids.get(record)
                && let Some(posed) = &grid.posed
            {
                write_the_pose(records, first, weights, joints)?;
                let held = PoseHeld::of(records, first)?;
                placed.local_bounds = posed.bounds(&grid.local_bounds, &held);
                placed.pose = held.number();
            }
            if let Some(index) = placed.see_through {
                moved.see_through.get_mut(index)?.middle = placed.middle();
            }
        }
        // A material's see-through meshes are copies of the drawing's, each found by its
        // first corner, so they stand where the drawing's do.
        let middles: HashMap<usize, [f64; 3]> = moved
            .see_through
            .iter()
            .map(|mesh| (mesh.first_corner, mesh.middle))
            .collect();
        let of_preview_surfaces = moved
            .preview_surface_corners
            .iter_mut()
            .map(|surface| &mut surface.corners);
        let of_documents = moved
            .materialx_corners
            .iter_mut()
            .map(|surface| &mut surface.corners);
        for corners in of_preview_surfaces.chain(of_documents) {
            for mesh in &mut corners.see_through {
                mesh.middle = *middles.get(&mesh.first_corner)?;
            }
        }
        let bounds = (moved.placed_records.iter())
            .map(PlacedRecord::framed_bounds)
            .fold(self.reached_by_the_cards, |bounds, placed| {
                bounds.union(placed)
            });
        moved.bounds = (!bounds.is_empty()).then_some(bounds);
        moved.stand_the_lights_again(self);
        Some(moved)
    }
}
