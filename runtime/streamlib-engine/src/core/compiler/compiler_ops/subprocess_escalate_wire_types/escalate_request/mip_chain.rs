// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// Fill every mip level of a texture below level 0 from level 0, each level
/// a linear-filtered halving of the one before. The host records, submits
/// and waits before it answers, so the next kernel to sample the texture sees
/// the whole chain; no timeline value crosses back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestFillMipChain {
    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// The id `acquire_texture` answered for a texture acquired with more
    /// than one mip level, whose level 0 a kernel has written.
    pub(crate) surface_id: String,
}
