// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The stretches of an index buffer one draw reads.

use super::PrimitiveTopology;

/// One stretch of an index buffer a draw reads of several: `index_count`
/// indices from `first_index`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexRange {
    pub first_index: u32,
    pub index_count: u32,
}

impl PrimitiveTopology {
    /// Whether the vertex after the first `vertex_count` of a draw starts a
    /// primitive sharing none of them, so a second draw going on from there
    /// draws what one draw of both does. A strip or a fan never does.
    pub(crate) fn ends_a_primitive_after(self, vertex_count: u32) -> bool {
        match self {
            Self::PointList => true,
            Self::LineList => vertex_count.is_multiple_of(2),
            Self::TriangleList => vertex_count.is_multiple_of(3),
            Self::LineStrip | Self::TriangleStrip | Self::TriangleFan => false,
        }
    }
}
