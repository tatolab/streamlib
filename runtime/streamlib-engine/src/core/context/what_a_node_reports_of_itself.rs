// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a node says of itself through either view of its context, for the graph to show on it:
//! whether it is ready, what it holds, its timings and the work it does in the background, and the
//! blocks it times and values it reports.

use std::borrow::Cow;
use std::marker::PhantomData;
use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::NodeContentsRowOnTheWire;

use super::{RuntimeContext, RuntimeContextFullAccess, RuntimeContextLimitedAccess};
use crate::core::error::Result;
use crate::core::media_clock::MediaClock;
use crate::core::performance_recording::{
    BlockUnderWay, BlocksAndValuesOfANode, RecordsTheMessagesOfANode,
    TakesTheBlocksAndValuesOfARow, TakesTheMarkedMessagesOfARow, WhoseBlockItIs,
    this_thread_runs_the_node_of,
};

/// A block of a node's being timed on this thread, over as it is dropped. See
/// [`RuntimeContextFullAccess::timed_block`].
#[must_use = "a block is timed until this is dropped"]
pub struct TimedBlock<'node> {
    context: &'node RuntimeContext,
    under_way: Option<BlockUnderWay>,
    began_as_the_thread_panicked: bool,
    /// Its thread is the one it began on.
    stays_on_its_thread: PhantomData<*const ()>,
}

impl<'node> TimedBlock<'node> {
    fn beginning(context: &'node RuntimeContext, name: &str) -> Self {
        Self {
            context,
            began_as_the_thread_panicked: std::thread::panicking(),
            under_way: context.begin_a_block_of_the_node(name),
            stays_on_its_thread: PhantomData,
        }
    }
}

impl Drop for TimedBlock<'_> {
    fn drop(&mut self) {
        if let Some(under_way) = self.under_way.take() {
            let raised = std::thread::panicking() && !self.began_as_the_thread_panicked;
            self.context.finish_a_block_of_the_node(under_way, raised);
        }
    }
}

impl RuntimeContext {
    /// Have `records_messages`, one end of the node's links, record what becomes of their messages
    /// while its project is recorded.
    pub(crate) fn record_the_messages_of_its_node_with(
        &self,
        records_messages: &RecordsTheMessagesOfANode,
    ) {
        if let Some(row) = self.row_of_the_node_in_recordings {
            records_messages.hand_the_marked_ones_to(Arc::new(TakesTheMarkedMessagesOfARow {
                recorder: Arc::clone(&self.loaded_project.performance_recorder),
                row,
            }));
        }
    }

    /// Have a recording show the lines this thread logs and the graphics work it does, which runs
    /// the node alone, on its rows.
    pub(crate) fn show_what_this_thread_does_on_its_node(&self) {
        if let Some(row) = self.row_of_the_node_in_recordings {
            this_thread_runs_the_node_of(
                Arc::clone(&self.loaded_project.performance_recorder),
                row,
            );
        }
    }

    /// What the node's blocks and values go to beside what records them, while they are recorded;
    /// `None` for the shared context.
    fn blocks_and_values_of_the_node(
        &self,
    ) -> Option<(&BlocksAndValuesOfANode, TakesTheBlocksAndValuesOfARow<'_>)> {
        let node_timings = self.node_timings.as_deref()?;
        let goes_to = TakesTheBlocksAndValuesOfARow {
            recorder: &self.loaded_project.performance_recorder,
            row: self.row_of_the_node_in_recordings?,
        };
        Some((&node_timings.blocks_and_values, goes_to))
    }

    fn its_project_is_recorded(&self) -> bool {
        self.loaded_project
            .performance_recorder
            .a_recording_is_under_way()
    }

    fn begin_a_block_of_the_node(&self, name: &str) -> Option<BlockUnderWay> {
        let (blocks_and_values, goes_to) = self.blocks_and_values_of_the_node()?;
        Some(blocks_and_values.begin_a_block(
            Cow::Borrowed(name),
            WhoseBlockItIs::TheNodesOwnCode,
            None,
            self.project_clock.as_ref(),
            &goes_to,
            self.its_project_is_recorded(),
        ))
    }

    fn finish_a_block_of_the_node(&self, block: BlockUnderWay, raised: bool) {
        if let Some((blocks_and_values, goes_to)) = self.blocks_and_values_of_the_node() {
            blocks_and_values.finish_a_block(block, raised, &goes_to);
        }
    }

    fn report_a_value_of_the_node(&self, name: &str, value: f64) {
        if let Some((blocks_and_values, goes_to)) = self.blocks_and_values_of_the_node() {
            blocks_and_values.report_a_value(
                name,
                value,
                self.project_clock.as_ref(),
                &goes_to,
                self.its_project_is_recorded(),
            );
        }
    }

    fn report_a_timing_of_the_node(&self, name: &str, milliseconds: f64) -> Result<()> {
        self.blocks_and_values_of_the_node()
            .map_or(Ok(()), |(blocks_and_values, goes_to)| {
                blocks_and_values.add_a_time_the_node_reports(
                    name,
                    milliseconds,
                    MediaClock::now().as_nanos() as u64,
                    &goes_to,
                )
            })
    }
}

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
    /// over 64 bytes of UTF-8 or holding a zero byte, and a time that is negative or not a
    /// number. Its names are [`Self::timed_block`]'s.
    pub fn report_timing(&self, name: &str, milliseconds: f64) -> Result<()> {
        self.host_base()
            .report_a_timing_of_the_node(name, milliseconds)
    }

    /// Time what the node does until the answer is dropped, as the block `name` inside its run: a
    /// recording of its project draws it there, blocks begun inside it within it, and the graph
    /// shows the name's average as it does [`Self::report_timing`]'s. Never
    /// refused: a name is cut to 64 bytes of UTF-8, and past 256 names a node's others go by
    /// `other names`.
    pub fn timed_block<'node>(&'node self, name: &str) -> TimedBlock<'node> {
        TimedBlock::beginning(self.host_base(), name)
    }

    /// Report that what `name` names is `value` now, such as how many people were found: Studio
    /// shows the last value of each name as the project runs, and a recording of the node's project
    /// draws the values of each name as a stepped line. Never refused, its names as
    /// [`Self::timed_block`]'s are; a value that is not a number is left out.
    pub fn report_value(&self, name: &str, value: f64) {
        self.host_base().report_a_value_of_the_node(name, value);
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

    /// See [`RuntimeContextFullAccess::timed_block`].
    pub fn timed_block<'node>(&'node self, name: &str) -> TimedBlock<'node> {
        TimedBlock::beginning(self.host_base(), name)
    }

    /// See [`RuntimeContextFullAccess::report_value`].
    pub fn report_value(&self, name: &str, value: f64) {
        self.host_base().report_a_value_of_the_node(name, value);
    }
}
