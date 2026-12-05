// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};
use streamlib_runtime_client_contract::local_api_wire_contract::NodeContentsRowOnTheWire;

/// What the helper's node holds inside it, such as a scene's prims, or `null` once it holds
/// nothing to show: the graph shows the rows on the node until the next report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestSetNodeContents {
    /// One row each, parents before their children; `null` takes the rows away.
    pub(crate) contents: Option<Vec<NodeContentsRowOnTheWire>>,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,
}
