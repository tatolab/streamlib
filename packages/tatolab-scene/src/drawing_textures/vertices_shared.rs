// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which vertex each corner of a drawing is drawn as: one vertex for every corner that holds the
//! same floats, so the vertex stage places the point of a smooth mesh once for the six or so
//! triangles that meet there.
//!
//! Every triangle's corners hold the normal of its own front, which the fragment stage takes from
//! the triangle's first corner alone and reads for a single-sided mesh alone. So the other two
//! corners may be drawn as a vertex of another front, and so may all three of a double-sided mesh.

use std::ops::Range;

use super::{FACES_OFFSET, FLOATS_PER_CORNER};

/// Where in a corner's floats the normal of its triangle's front is.
pub(super) const FRONT: Range<usize> = FACES_OFFSET - 3..FACES_OFFSET;

/// No vertex.
const NONE: u32 = u32::MAX;

/// What the corners of a grid may differ in and still be drawn as one vertex.
pub(super) enum Shares {
    /// Each corner is a vertex of its own, as where the shaders read more of a corner by its index
    /// than its floats hold.
    Nothing,
    /// The front of their triangles, but for the first corner of each.
    AllButTheFirstCornersFront,
    /// The front of their triangles.
    AllButTheFront,
}

/// The vertices of one grid seen so far, by what their corners hold.
struct Seen<'floats> {
    floats: &'floats [f32],
    /// Whether two corners of different fronts differ.
    with_the_front: bool,
    /// A corner in each slot taken, a power of two of them, at most half taken.
    slots: Vec<u32>,
}

impl<'floats> Seen<'floats> {
    fn of_at_most(corners: usize, floats: &'floats [f32], with_the_front: bool) -> Self {
        Self {
            floats,
            with_the_front,
            slots: vec![NONE; (2 * corners).next_power_of_two()],
        }
    }

    /// The bits of the floats of `corner` that tell it from another.
    fn held(&self, corner: u32) -> impl Iterator<Item = u32> {
        let first = corner as usize * FLOATS_PER_CORNER;
        let skipped = if self.with_the_front { 0..0 } else { FRONT };
        self.floats[first..first + FLOATS_PER_CORNER]
            .iter()
            .enumerate()
            .filter(move |(at, _)| !skipped.contains(at))
            .map(|(_, float)| float.to_bits())
    }

    /// The vertex `corner` is drawn as: the first corner seen to hold the same, or itself.
    fn vertex_of(&mut self, corner: u32) -> u32 {
        let hash = self.held(corner).fold(0_u64, |hash, bits| {
            (hash.rotate_left(5) ^ u64::from(bits)).wrapping_mul(0x517c_c1b7_2722_0a95)
        });
        let most = self.slots.len() - 1;
        let mut slot = (hash >> 32) as usize & most;
        loop {
            match self.slots[slot] {
                NONE => {
                    self.slots[slot] = corner;
                    return corner;
                }
                seen if self.held(seen).eq(self.held(corner)) => return seen,
                _ => slot = (slot + 1) & most,
            }
        }
    }
}

/// For each of `corners`, the first of them that holds the same in `floats` but for its front.
pub(super) fn vertex_but_for_the_front(floats: &[f32], corners: Range<usize>) -> Vec<u32> {
    let mut seen = Seen::of_at_most(corners.len(), floats, false);
    (corners.start as u32..corners.end as u32)
        .map(|corner| seen.vertex_of(corner))
        .collect()
}

/// The vertex each corner of `floats` is drawn as, by its index: of `grids`, which follow each
/// other from the first corner on, each its corners and what those of it share.
pub(super) fn vertex_of_each_corner(
    floats: &[f32],
    grids: impl Iterator<Item = (Range<usize>, Shares)>,
) -> Vec<u32> {
    let mut vertices: Vec<u32> = Vec::with_capacity(floats.len() / FLOATS_PER_CORNER);
    for (corners, shares) in grids {
        let indices = corners.start as u32..corners.end as u32;
        let count = corners.len();
        match shares {
            Shares::Nothing => vertices.extend(indices),
            Shares::AllButTheFront => {
                let mut seen = Seen::of_at_most(count, floats, false);
                vertices.extend(indices.map(|corner| seen.vertex_of(corner)));
            }
            Shares::AllButTheFirstCornersFront => {
                let mut firsts = Seen::of_at_most(count.div_ceil(3), floats, true);
                let mut seen = Seen::of_at_most(count, floats, false);
                // The first corners alone, which the others are then drawn as where they can be.
                let first_of = corners.start;
                vertices.resize(corners.end, NONE);
                for corner in indices.clone().step_by(3) {
                    let vertex = firsts.vertex_of(corner);
                    vertices[corner as usize] = vertex;
                    seen.vertex_of(vertex);
                }
                for corner in indices {
                    if !(corner as usize - first_of).is_multiple_of(3) {
                        vertices[corner as usize] = seen.vertex_of(corner);
                    }
                }
            }
        }
    }
    vertices
}
