// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A helper-placed node reporting the work it does in the background: every piece, held from the
//! helper's report until the engine's lifecycle loop shows them on the node, and replaced by the
//! next.

use parking_lot::Mutex;
use streamlib_runtime_client_contract::local_api_wire_contract::NodeBackgroundWorkOnTheWire;

use super::port_stream_facts::WhatAHelperPlacedNodeReaches;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestSetNodeBackgroundWork;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseOk;

/// The work the node does in the background, as its helper last reported; none before any report.
#[derive(Debug, Default)]
pub(crate) struct NodeBackgroundWorkReports {
    background_work: Mutex<Vec<NodeBackgroundWorkOnTheWire>>,
}

impl NodeBackgroundWorkReports {
    /// Keep `background_work` in place of what was reported before.
    pub(crate) fn record(&self, background_work: Vec<NodeBackgroundWorkOnTheWire>) {
        *self.background_work.lock() = background_work;
    }

    /// The work the node does in the background, as its helper last reported.
    pub(crate) fn background_work(&self) -> Vec<NodeBackgroundWorkOnTheWire> {
        self.background_work.lock().clone()
    }
}

/// Record the work the node does in the background.
pub(super) fn handle_set_node_background_work(
    what_the_node_reaches: &WhatAHelperPlacedNodeReaches,
    rid: String,
    request: EscalateRequestSetNodeBackgroundWork,
) -> EscalateResponse {
    what_the_node_reaches
        .node_background_work_reports
        .record(request.background_work);
    EscalateResponse::Ok(EscalateResponseOk {
        request_id: rid,
        ..Default::default()
    })
}
