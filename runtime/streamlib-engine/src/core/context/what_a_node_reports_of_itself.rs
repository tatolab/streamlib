// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a node says of itself through either view of its context, for the graph to show on it:
//! whether it is ready, what it holds, its timings and the work it does in the background.

use streamlib_runtime_client_contract::local_api_wire_contract::NodeContentsRowOnTheWire;

use super::{RuntimeContextFullAccess, RuntimeContextLimitedAccess};
use crate::core::error::Result;

impl RuntimeContextFullAccess<'_> {
    /// Report the node running but not ready, in `reason`'s words — a setting
    /// left unset, a file that is missing — in place of failing it: the comp
    /// keeps running and the graph shows `reason` on the node until
    /// [`Self::report_ready`]. An in-process node keeps its own outputs
    /// flowing meanwhile; the runtime sends transparent frames only for a node
    /// its helper process hosts.
    pub fn report_not_ready(&self, reason: impl Into<String>) {
        self.host_base()
            .report_why_the_node_is_not_ready(Some(reason.into()));
    }

    /// Report the node ready again after [`Self::report_not_ready`].
    pub fn report_ready(&self) {
        self.host_base().report_why_the_node_is_not_ready(None);
    }

    /// Report the work `name` names, such as a download, under way in the background while the
    /// node runs, `share_done` of it done from 0 to 1 where the node can tell. The graph shows it
    /// on the node; the node's outputs, pace and readiness stay as they are. Work left under way
    /// when the node stops or fails is no longer shown. Refused for an empty name or one over 200
    /// bytes of UTF-8, a share outside 0 to 1, and a 33rd piece under way at once.
    pub fn report_background_work(&self, name: &str, share_done: Option<f64>) -> Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_under_way(name, share_done))
    }

    /// Report the background work `name` names done.
    pub fn report_background_work_done(&self, name: &str) -> Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_done(name))
    }

    /// Report the background work `name` names failed, for `reason`, which is not empty.
    pub fn report_background_work_failed(&self, name: &str, reason: &str) -> Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_failed(name, reason))
    }

    /// Report what the node holds inside it, such as a scene's prims, one row each with
    /// parents before their children: the graph shows them on the node until the next report,
    /// and `None` takes them away.
    pub fn report_contents(&self, contents: Option<Vec<NodeContentsRowOnTheWire>>) {
        self.host_base()
            .report_the_contents_of_the_node(contents.map(Into::into));
    }

    /// Report that the node spent `milliseconds` on what `name` names, such as its frame or
    /// one pass of it: the graph shows each name's average over the last second in the node's
    /// metrics, in the order the node first reported each. Refused for an empty name, a name
    /// over 32 bytes of UTF-8 or holding a zero byte, a 25th name, and a time that is negative
    /// or not a number.
    pub fn report_timing(&self, name: &str, milliseconds: f64) -> Result<()> {
        self.host_base()
            .report_a_timing_of_the_node(name, milliseconds)
    }
}

impl RuntimeContextLimitedAccess<'_> {
    /// See [`RuntimeContextFullAccess::report_not_ready`].
    pub fn report_not_ready(&self, reason: impl Into<String>) {
        self.host_base()
            .report_why_the_node_is_not_ready(Some(reason.into()));
    }

    /// See [`RuntimeContextFullAccess::report_ready`].
    pub fn report_ready(&self) {
        self.host_base().report_why_the_node_is_not_ready(None);
    }

    /// See [`RuntimeContextFullAccess::report_background_work`].
    pub fn report_background_work(&self, name: &str, share_done: Option<f64>) -> Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_under_way(name, share_done))
    }

    /// See [`RuntimeContextFullAccess::report_background_work_done`].
    pub fn report_background_work_done(&self, name: &str) -> Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_done(name))
    }

    /// See [`RuntimeContextFullAccess::report_background_work_failed`].
    pub fn report_background_work_failed(&self, name: &str, reason: &str) -> Result<()> {
        self.host_base()
            .report_background_work_of_the_node(|work| work.report_failed(name, reason))
    }

    /// See [`RuntimeContextFullAccess::report_contents`].
    pub fn report_contents(&self, contents: Option<Vec<NodeContentsRowOnTheWire>>) {
        self.host_base()
            .report_the_contents_of_the_node(contents.map(Into::into));
    }

    /// See [`RuntimeContextFullAccess::report_timing`].
    pub fn report_timing(&self, name: &str, milliseconds: f64) -> Result<()> {
        self.host_base()
            .report_a_timing_of_the_node(name, milliseconds)
    }
}
