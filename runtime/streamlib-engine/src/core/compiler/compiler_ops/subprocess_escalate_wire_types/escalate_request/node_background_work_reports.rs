// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};
use streamlib_runtime_client_contract::local_api_wire_contract::NodeBackgroundWorkOnTheWire;

/// The work the helper's node does in the background while it runs, each piece as the node last
/// reported it: the graph shows them on the node in place of those before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalateRequestSetNodeBackgroundWork {
    /// Each piece, in the order it last began.
    pub(crate) background_work: Vec<NodeBackgroundWorkOnTheWire>,

    /// Correlates request with response. UUID string.
    pub(crate) request_id: String,
}
