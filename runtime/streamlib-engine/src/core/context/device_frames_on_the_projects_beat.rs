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
    /// frame once it is written; as it is otherwise.
    pub fn write_on_a_device_frame<Written>(
        &self,
        sequence: u64,
        capture_machine_ns: i64,
        write: impl FnOnce() -> Written,
    ) -> Written {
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
}
