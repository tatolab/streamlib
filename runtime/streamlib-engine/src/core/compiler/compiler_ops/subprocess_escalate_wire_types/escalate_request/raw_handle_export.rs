// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

/// Order a raw-handle export of a texture after its writes, before the
/// helper hands the handle out: the host answers once every write submitted
/// to the texture has completed, and waits on every later write of it before
/// answering the batch that wrote it, since the handle's reader waits on
/// nothing the engine signals.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestOrderARawHandleExport {
    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,

    /// The id of the texture whose memory the helper hands out.
    pub(crate) surface_id: String,
}
