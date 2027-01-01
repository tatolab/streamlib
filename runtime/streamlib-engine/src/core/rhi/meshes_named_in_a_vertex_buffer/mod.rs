// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which mesh each triangle of an indexed draw belongs to, told from the vertices it is of.

use std::sync::Arc;

use super::IndexRange;
use crate::core::error::{Error, Result};

/// The meshes a vertex buffer holds one after another, each by the name its node calls it. Every
/// vertex belongs to one of them, counted from where a draw binds the buffer.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct MeshesNamedInAVertexBuffer {
    /// The first vertex of each, in order, the first of them vertex 0.
    first_vertices: Vec<u32>,
    names: Vec<Arc<str>>,
}

impl MeshesNamedInAVertexBuffer {
    /// Refused unless each mesh has a name and begins no earlier than the one before it, the first
    /// at vertex 0.
    pub(crate) fn beginning_at(first_vertices: Vec<u32>, names: Vec<String>) -> Result<Self> {
        if first_vertices.len() != names.len() {
            return Err(Error::Configuration(format!(
                "first_vertices holds {} mesh(es) and names {}; each mesh has one of both",
                first_vertices.len(),
                names.len()
            )));
        }
        if first_vertices.first().is_some_and(|first| *first != 0) || !first_vertices.is_sorted() {
            return Err(Error::Configuration(
                "first_vertices starts at vertex 0 and never goes back: each mesh's vertices \
                 follow those of the mesh before it"
                    .to_owned(),
            ));
        }
        Ok(Self {
            first_vertices,
            names: names.into_iter().map(Arc::from).collect(),
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub(crate) fn name_of(&self, mesh: MeshOfAVertexBuffer) -> &Arc<str> {
        &self.names[mesh.0 as usize]
    }

    /// The mesh `vertex` belongs to; of several beginning there, the last, the others being empty.
    fn mesh_of(&self, vertex: i64) -> MeshOfAVertexBuffer {
        let begun_by_then = self
            .first_vertices
            .partition_point(|first| i64::from(*first) <= vertex);
        MeshOfAVertexBuffer(begun_by_then.saturating_sub(1) as u32)
    }

    /// Each stretch of triangles of one mesh among those whose `indices`, offset by
    /// `vertex_offset`, begin at index `first_index` of their buffer. A triangle is of the mesh its
    /// first vertex belongs to.
    pub(crate) fn stretches_of_one_mesh(
        &self,
        first_index: u32,
        indices: impl Iterator<Item = u32>,
        vertex_offset: i32,
    ) -> Vec<StretchOfOneMesh> {
        let mut stretches: Vec<StretchOfOneMesh> = Vec::new();
        // The vertices of the stretch's own mesh, among which the next triangle's mostly are.
        let mut vertices_of_the_last = 0..0;
        for (triangle, index) in (0..).zip(indices.step_by(3)) {
            let vertex = i64::from(index) + i64::from(vertex_offset);
            if vertices_of_the_last.contains(&vertex) {
                continue;
            }
            let mesh = self.mesh_of(vertex);
            vertices_of_the_last = self.vertices_of(mesh);
            stretches.push(StretchOfOneMesh {
                first_index: first_index + triangle * 3,
                mesh,
            });
        }
        stretches
    }

    fn vertices_of(&self, mesh: MeshOfAVertexBuffer) -> std::ops::Range<i64> {
        let begins_at = |place: usize| self.first_vertices.get(place).copied().map(i64::from);
        let place = mesh.0 as usize;
        begins_at(place).unwrap_or(0)..begins_at(place + 1).unwrap_or(i64::MAX)
    }
}

/// A mesh by its place among those of its vertex buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct MeshOfAVertexBuffer(u32);

/// Triangles of one mesh, from index `first_index` of an index buffer to the next stretch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StretchOfOneMesh {
    first_index: u32,
    mesh: MeshOfAVertexBuffer,
}

/// An indexed draw taken apart by the meshes it draws: the same triangles in the same order.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct MeshesOfADraw {
    pub(crate) named: Arc<MeshesNamedInAVertexBuffer>,
    /// Never empty.
    pub(crate) parts: Vec<PartOfADraw>,
}

/// Triangles of one mesh a draw reads one after another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PartOfADraw {
    pub(crate) reads: IndexRange,
    pub(crate) mesh: MeshOfAVertexBuffer,
}

impl MeshesOfADraw {
    /// The draw reading `ranges` of an index buffer whose triangles from `first_index` are
    /// `stretches`. `None` where it draws nothing, and where a range begins within a triangle or
    /// ends within one, so that no split of it draws the same.
    pub(crate) fn of_a_draw_reading(
        ranges: &[IndexRange],
        first_index: u32,
        stretches: &[StretchOfOneMesh],
        named: Arc<MeshesNamedInAVertexBuffer>,
    ) -> Option<Self> {
        let mut parts = Vec::new();
        for range in ranges {
            if !range
                .first_index
                .checked_sub(first_index)?
                .is_multiple_of(3)
                || !range.index_count.is_multiple_of(3)
            {
                return None;
            }
            let end = range.first_index + range.index_count;
            let mut from = range.first_index;
            let mut place =
                stretches.partition_point(|stretch| stretch.first_index <= range.first_index);
            while from < end {
                let mesh = stretches.get(place.checked_sub(1)?)?.mesh;
                let until = stretches
                    .get(place)
                    .map_or(end, |next| next.first_index.min(end));
                parts.push(PartOfADraw {
                    reads: IndexRange {
                        first_index: from,
                        index_count: until - from,
                    },
                    mesh,
                });
                from = until;
                place += 1;
            }
        }
        (!parts.is_empty()).then_some(Self { named, parts })
    }
}

#[cfg(test)]
mod tests;
