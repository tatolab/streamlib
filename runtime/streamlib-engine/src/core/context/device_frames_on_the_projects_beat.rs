// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a node that captures from a device writes each frame on its project's beat: while the
//! project's clock names this node, by its name, as the node whose device frames drive the beat,
//! each frame is written on the tick its device sequence maps to, so what it writes carries that
//! tick, and the engine publishes the tick once the frame is written. The name is resolved again
//! each time the graph changes, so a node renamed away from it, or one added under it, follows
//! the clock. Any other node's frames are written as they always were.

use std::sync::Arc;

use super::ProjectClock;
use crate::core::execution::continuous_schedule::TickOfARun;

/// A node's way of writing its device's frames on its project's beat. Clone it onto the thread
/// that captures.
#[derive(Clone)]
pub struct DeviceFramesOnTheProjectsBeat {
    project_clock: Arc<ProjectClock>,
    node_run_id: Option<String>,
}

impl std::fmt::Debug for DeviceFramesOnTheProjectsBeat {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DeviceFramesOnTheProjectsBeat")
            .field("node_run_id", &self.node_run_id)
            .finish_non_exhaustive()
    }
}

impl DeviceFramesOnTheProjectsBeat {
    /// The way the node `node_run_id` writes its frames on the beat of `project_clock`.
    pub(crate) fn of_the_node(
        project_clock: Arc<ProjectClock>,
        node_run_id: Option<String>,
    ) -> Self {
        Self {
            project_clock,
            node_run_id,
        }
    }

    /// Whether the project's clock names this node now as the one whose frames drive its beat.
    pub fn drives_the_projects_beat(&self) -> bool {
        self.node_run_id
            .as_deref()
            .is_some_and(|node_run_id| self.project_clock.its_beat_source_is_the_node(node_run_id))
    }

    /// Run `write`, which writes the device frame of place `sequence` in the device's sequence,
    /// counting the frames it dropped, captured at machine monotonic `capture_machine_ns`: on the
    /// tick the frame maps to while this node drives the project's beat, the engine told of the
    /// frame once `write` returns `Ok`, and not when it fails; as it is otherwise.
    pub fn write_on_a_device_frame<Written, Failure>(
        &self,
        sequence: u64,
        capture_machine_ns: i64,
        write: impl FnOnce() -> Result<Written, Failure>,
    ) -> Result<Written, Failure> {
        match self.node_run_id.as_deref() {
            Some(node_run_id) => self.project_clock.write_on_a_device_frame(
                node_run_id,
                sequence,
                capture_machine_ns,
                write,
            ),
            None => write(),
        }
    }

    /// The tick this node, placed in a helper, is to write the device frame of place `sequence`,
    /// captured at machine monotonic `capture_machine_ns`, on; `None` unless it drives the
    /// project's beat. The frame is reported once its helper says it wrote it.
    pub(crate) fn decide_the_tick_its_helper_writes_a_frame_on(
        &self,
        sequence: u64,
        capture_machine_ns: i64,
    ) -> Option<TickOfARun> {
        self.project_clock
            .decide_the_tick_of_a_device_frame_its_helper_writes(
                self.node_run_id.as_deref()?,
                sequence,
                capture_machine_ns,
            )
    }

    /// Report the frame this node's helper wrote on the tick `tick_index` it was told; `false`
    /// when this node no longer drives the beat or that frame's report no longer waits.
    pub(crate) fn report_the_frame_its_helper_wrote(&self, tick_index: i64) -> bool {
        self.drives_the_projects_beat()
            && self
                .project_clock
                .report_the_device_frame_its_helper_wrote(tick_index)
    }
}
