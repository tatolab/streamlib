// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The stretches of an index buffer one draw reads.

/// One stretch of an index buffer a draw reads of several: `index_count`
/// indices from `first_index`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexRange {
    pub first_index: u32,
    pub index_count: u32,
}
