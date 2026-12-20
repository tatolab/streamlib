// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a node that renders through a frame program publishes each tick it submits as one of its
//! project's render submissions: when it went, how long after the node's one before, and how long
//! the GPU took on the node's latest tick whose times came back.

use std::sync::Arc;

use parking_lot::Mutex;
use streamlib_ipc_types::{FrameProgramTickAnswered, FrameProgramTickOutcome};

use super::{ProjectClock, RenderSubmission};

/// A node's render submissions on its project's clock board. Clone it onto the thread that
/// answers its ticks.
#[derive(Clone)]
pub(crate) struct RenderSubmissionsOfOneNode {
    project_clock: Arc<ProjectClock>,
    its_submissions_so_far: Arc<Mutex<ItsSubmissionsSoFar>>,
}

impl std::fmt::Debug for RenderSubmissionsOfOneNode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RenderSubmissionsOfOneNode")
            .finish_non_exhaustive()
    }
}

/// What the node's submissions so far say about its next.
#[derive(Clone, Copy, Debug, Default)]
struct ItsSubmissionsSoFar {
    /// When its newest went, on the machine's monotonic clock; `None` before its first.
    newest_submitted_at_machine_ns: Option<i64>,
    /// The GPU's time on its latest tick whose times came back; zero before any did.
    latest_gpu_execution_ns: i64,
}

impl RenderSubmissionsOfOneNode {
    /// The render submissions of a node of the project `project_clock` runs.
    pub(crate) fn of_a_node_on(project_clock: Arc<ProjectClock>) -> Self {
        Self {
            project_clock,
            its_submissions_so_far: Arc::default(),
        }
    }

    /// Publish the tick `answered` answers as the project's newest render submission, begun at
    /// machine monotonic `tick_began_at_machine_ns` and answered at `answered_at_machine_ns`, when
    /// it ran; a tick dropped or refused submits nothing, though the GPU times its answer carries
    /// are kept. The GPU's time on the node's latest tick whose times came back is what this one
    /// is expected to take.
    pub(crate) fn publish_the_tick_answered(
        &self,
        answered: &FrameProgramTickAnswered,
        tick_began_at_machine_ns: i64,
        answered_at_machine_ns: i64,
    ) {
        let mut so_far = self.its_submissions_so_far.lock();
        if let Some(gpu_execution_ns) = answered
            .gpu_times_carried()
            .iter()
            .rev()
            .find(|carried| carried.is_of_the_whole_tick())
            .map(|whole_tick| i64::try_from(whole_tick.gpu_ns).unwrap_or(i64::MAX))
        {
            so_far.latest_gpu_execution_ns = gpu_execution_ns;
        }
        let completed_before_its_answer = match answered.outcome() {
            Some(FrameProgramTickOutcome::Submitted) => false,
            Some(FrameProgramTickOutcome::Completed) => true,
            _ => return,
        };
        let render_cadence_ns = so_far.newest_submitted_at_machine_ns.map_or(0, |before| {
            answered_at_machine_ns.saturating_sub(before).max(0)
        });
        so_far.newest_submitted_at_machine_ns = Some(answered_at_machine_ns);
        let submission = RenderSubmission {
            tick_began_at_machine_ns,
            submitted_at_machine_ns: answered_at_machine_ns,
            render_cadence_ns,
            gpu_execution_ns: so_far.latest_gpu_execution_ns,
            frames_in_flight: answered.frames_in_flight,
            completed_before_its_answer,
        };
        drop(so_far);
        self.project_clock.publish_a_render_submission(submission);
    }
}
