// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How big a top-level structure is and how far the boxes of what it places overlap: what says why
//! a ray traced through it is dear, since no card counts what a ray is tested against.

use super::{TlasInstanceDesc, VulkanAccelerationStructureInner};

/// The box a mesh's corners lie in, in its own space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BoxOfAMesh {
    lowest: [f32; 3],
    highest: [f32; 3],
}

impl BoxOfAMesh {
    /// `None` for one that is empty or not finite.
    pub(crate) fn between(lowest: [f32; 3], highest: [f32; 3]) -> Option<Self> {
        let is_one = lowest
            .iter()
            .zip(&highest)
            .all(|(low, high)| low.is_finite() && high.is_finite() && low <= high);
        is_one.then_some(Self { lowest, highest })
    }

    /// The box `corners` lie in, each three numbers one after another.
    pub(super) fn around(corners: &[f32]) -> Option<Self> {
        let (mut lowest, mut highest) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for corner in corners.as_chunks::<3>().0 {
            for axis in 0..3 {
                lowest[axis] = lowest[axis].min(corner[axis]);
                highest[axis] = highest[axis].max(corner[axis]);
            }
        }
        Self::between(lowest, highest)
    }

    /// The box around this one placed by the row-major 3×4 `transform`.
    fn placed_by(&self, transform: &[[f32; 4]; 3]) -> PlacedBox {
        let mut placed = PlacedBox::NOTHING;
        for (axis, row) in transform.iter().enumerate() {
            let row = row.map(f64::from);
            let (mut middle, mut half) = (row[3], 0.0);
            for column in 0..3 {
                let (low, high) = (
                    f64::from(self.lowest[column]),
                    f64::from(self.highest[column]),
                );
                middle += row[column] * f64::midpoint(low, high);
                half += row[column].abs() * (high - low) / 2.0;
            }
            placed.lowest[axis] = middle - half;
            placed.highest[axis] = middle + half;
        }
        placed
    }
}

/// A box in the space rays are traced in.
#[derive(Debug, Clone, Copy)]
struct PlacedBox {
    lowest: [f64; 3],
    highest: [f64; 3],
}

impl PlacedBox {
    const NOTHING: Self = Self {
        lowest: [f64::INFINITY; 3],
        highest: [f64::NEG_INFINITY; 3],
    };

    fn with(self, other: &Self) -> Self {
        Self {
            lowest: std::array::from_fn(|axis| self.lowest[axis].min(other.lowest[axis])),
            highest: std::array::from_fn(|axis| self.highest[axis].max(other.highest[axis])),
        }
    }

    fn volume_and_surface(&self) -> [f64; 2] {
        let [wide, high, deep] = std::array::from_fn(|axis| self.highest[axis] - self.lowest[axis]);
        [
            wide * high * deep,
            2.0 * (wide * high + high * deep + deep * wide),
        ]
    }
}

/// How far the boxes of what a structure places overlap, each in thousandths and `None` where a
/// box is not known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct OverlapOfPlacedBoxes {
    /// How many boxes 1000 points anywhere in the box around them all lie in; `None` too where that
    /// box is flat.
    pub(crate) around_a_thousand_points: Option<u64>,
    /// How many boxes 1000 lines passing through the box around them all, from everywhere alike,
    /// pass through.
    pub(crate) met_by_a_thousand_rays: Option<u64>,
}

impl OverlapOfPlacedBoxes {
    /// Of each box in `placed` by its transform.
    pub(super) fn of<'placed>(
        placed: impl Iterator<Item = (Option<BoxOfAMesh>, &'placed [[f32; 4]; 3])>,
    ) -> Self {
        let (mut whole, mut in_all) = (PlacedBox::NOTHING, [0.0; 2]);
        for (lies_in, transform) in placed {
            let Some(lies_in) = lies_in else {
                return Self::default();
            };
            let placed = lies_in.placed_by(transform);
            whole = whole.with(&placed);
            for (sum, one) in in_all.iter_mut().zip(placed.volume_and_surface()) {
                *sum += one;
            }
        }
        // A point of a convex box lies in one inside it as often as their volumes say, and a line
        // through it passes through that one as often as their surfaces say.
        let [in_volume, in_surface] = in_all;
        let [volume, surface] = whole.volume_and_surface();
        let in_a_thousand = |boxes: f64, all: f64| {
            let share = 1000.0 * boxes / all;
            (all.is_finite() && share.is_finite()).then(|| share.round() as u64)
        };
        Self {
            around_a_thousand_points: in_a_thousand(in_volume, volume),
            met_by_a_thousand_rays: in_a_thousand(in_surface, surface),
        }
    }
}

/// What a structure built once holds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct HeldByAStructure {
    pub(super) triangles: u64,
    /// How many structures it places.
    pub(super) placed: u64,
    pub(super) overlap: OverlapOfPlacedBoxes,
    /// Of its triangles, for one that holds them itself.
    pub(super) lies_in: Option<BoxOfAMesh>,
}

impl HeldByAStructure {
    /// What a top-level structure over `instances` holds.
    pub(super) fn of_instances(instances: &[TlasInstanceDesc]) -> Self {
        let of_each = || instances.iter().filter(|each| each.mask != 0);
        Self {
            triangles: each_structure_once(instances.iter().map(|each| &each.blas))
                .map(|structure| structure.held.triangles)
                .sum(),
            placed: of_each().count() as u64,
            overlap: OverlapOfPlacedBoxes::of(
                of_each().map(|each| (each.blas.host_inner().held.lies_in, &each.transform)),
            ),
            lies_in: None,
        }
    }
}

/// Each of `structures`, one placed several times once.
fn each_structure_once<'held>(
    structures: impl Iterator<Item = &'held super::VulkanAccelerationStructure>,
) -> impl Iterator<Item = &'held VulkanAccelerationStructureInner> {
    let mut seen = std::collections::HashSet::new();
    structures
        .filter(move |structure| seen.insert(structure.handle))
        .map(super::VulkanAccelerationStructure::host_inner)
}

/// What a ray traced through a top-level structure is tested against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StructureTracedThrough {
    /// A mesh's once, however often it is placed.
    pub(crate) triangles: u64,
    /// Those a ray may hit.
    pub(crate) placed: u64,
    /// With the structures it places, without the scratch building them takes.
    pub(crate) bytes: u64,
    pub(crate) overlap: OverlapOfPlacedBoxes,
}

impl VulkanAccelerationStructureInner {
    /// What a ray traced through this is tested against, as it was last built or placed.
    pub(crate) fn as_traced_through(&self) -> StructureTracedThrough {
        if let Some(meshes) = &self.meshes_of_a_scene {
            return meshes.as_traced_through(self.storage_size);
        }
        let of_those_it_places: u64 = each_structure_once(self.referenced_blases.iter())
            .map(|structure| structure.storage_size)
            .sum();
        StructureTracedThrough {
            triangles: self.held.triangles,
            placed: self.held.placed,
            bytes: self.storage_size + of_those_it_places,
            overlap: self.held.overlap,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHERE_IT_IS: [[f32; 4]; 3] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];

    fn a_box(sides: [f32; 3]) -> Option<BoxOfAMesh> {
        BoxOfAMesh::between([0.0; 3], sides)
    }

    fn overlap(placed: &[(Option<BoxOfAMesh>, [[f32; 4]; 3])]) -> [Option<u64>; 2] {
        let of = OverlapOfPlacedBoxes::of(placed.iter().map(|(lies_in, by)| (*lies_in, by)));
        [of.around_a_thousand_points, of.met_by_a_thousand_rays]
    }

    #[test]
    fn a_small_box_inside_a_large_one_adds_its_share_of_the_space_and_of_the_surface() {
        let (large, small) = (a_box([2.0; 3]), a_box([1.0; 3]));
        assert_eq!(overlap(&[(large, WHERE_IT_IS)]), [Some(1000), Some(1000)]);
        assert_eq!(
            overlap(&[(large, WHERE_IT_IS), (small, WHERE_IT_IS)]),
            [Some(1125), Some(1250)]
        );
    }

    #[test]
    fn boxes_apart_leave_space_between_them_in_none() {
        let moved = [[1.0, 0.0, 0.0, 3.0], WHERE_IT_IS[1], WHERE_IT_IS[2]];
        let one = a_box([1.0; 3]);
        // Around both is 4 by 1 by 1: half of it empty, and a surface of 18 around two of 6.
        assert_eq!(
            overlap(&[(one, WHERE_IT_IS), (one, moved)]),
            [Some(500), Some(667)]
        );
    }

    #[test]
    fn a_turned_mesh_is_in_the_box_around_its_turned_box() {
        // An eighth of a turn about the third axis, at the size that makes each row 1 and 1.
        let turned = [[1.0, -1.0, 0.0, 0.0], [1.0, 1.0, 0.0, 0.0], WHERE_IT_IS[2]];
        let around_it = a_box([2.0, 2.0, 1.0]);
        let one = overlap(&[
            (a_box([1.0; 3]), turned),
            (
                around_it,
                [[1.0, 0.0, 0.0, -1.0], WHERE_IT_IS[1], WHERE_IT_IS[2]],
            ),
        ]);
        assert_eq!(one, [Some(2000), Some(2000)]);
    }

    #[test]
    fn a_flat_mesh_is_around_no_point_and_still_met_by_rays() {
        let sheet = a_box([1.0, 1.0, 0.0]);
        assert_eq!(
            overlap(&[(sheet, WHERE_IT_IS), (sheet, WHERE_IT_IS)]),
            [None, Some(2000)]
        );
    }

    #[test]
    fn one_box_not_known_leaves_the_overlap_untold() {
        assert_eq!(
            overlap(&[(a_box([1.0; 3]), WHERE_IT_IS), (None, WHERE_IT_IS)]),
            [None, None]
        );
        assert_eq!(overlap(&[]), [None, None]);
        assert_eq!(BoxOfAMesh::between([1.0; 3], [0.0; 3]), None);
        assert_eq!(BoxOfAMesh::around(&[0.0, f32::NAN, 0.0]), None);
    }
}
