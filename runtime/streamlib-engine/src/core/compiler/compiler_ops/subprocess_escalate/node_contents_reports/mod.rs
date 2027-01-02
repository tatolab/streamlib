// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper-placed node reporting what it holds inside it: its rows, held from the helper's
//! report until the engine's lifecycle loop shows them on the node, and replaced by the next.

use parking_lot::Mutex;

use super::port_stream_facts::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestSetNodeContents;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseOk;
use crate::core::graph::NodeContents;

#[cfg(test)]
mod tests;

/// What the node holds inside it, as its helper last reported; `None` before any report.
#[derive(Debug, Default)]
pub(crate) struct NodeContentsReports {
    contents: Mutex<Option<NodeContents>>,
}

impl NodeContentsReports {
    /// Keep `contents`, or forget them for `None`. Rows the same as those kept leave the kept
    /// list in place, so no client reads them again.
    pub(crate) fn record(&self, contents: Option<NodeContents>) {
        let mut kept = self.contents.lock();
        if *kept != contents {
            *kept = contents;
        }
    }

    /// What the node holds inside it, as its helper last reported.
    pub(crate) fn contents(&self) -> Option<NodeContents> {
        self.contents.lock().clone()
    }
}

/// Record what the node holds inside it, or that it holds nothing to show.
pub(super) fn handle_set_node_contents(
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    rid: String,
    request: EscalateRequestSetNodeContents,
) -> EscalateResponse {
    what_the_node_reaches
        .node_contents_reports
        .record(request.contents.map(Into::into));
    EscalateResponse::Ok(EscalateResponseOk {
        request_id: rid,
        ..Default::default()
    })
}
