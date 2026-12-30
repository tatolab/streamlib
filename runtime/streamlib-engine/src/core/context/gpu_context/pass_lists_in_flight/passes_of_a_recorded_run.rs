// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The passes of a list in the recording of the project whose node submitted it.

use std::borrow::Cow;

use super::*;
use crate::core::performance_recording::{QueueARecordedPassRanOn, WhenGraphicsPassesRan};
use crate::vulkan::rhi::{WhoReadsTheNodesNamed, the_one_node_this_thread_submits_for};

impl PassListInFlight {
    /// The list's GPU times, `recorder`, which ran it as `submitted`, having completed it. The
    /// passes are recorded where it was submitted for a run that is.
    pub(super) fn gpu_times_read_off(
        &self,
        recorder: &mut RhiCommandRecorder,
        submitted: &PassListSubmitted,
    ) -> PassListGpuTimes {
        self.record_its_passes(recorder, submitted);
        PassListGpuTimes::read_off_the_recorder(
            recorder,
            &self.names_of_the_timed_passes,
            &submitted.timed_passes_in_the_order_marked,
        )
    }

    /// Record when each of the list's passes ran, in the order marked, where it was submitted for
    /// a run that is recorded: `recorder`, which ran it as `submitted`, has completed it.
    pub(super) fn record_its_passes(
        &self,
        recorder: &RhiCommandRecorder,
        submitted: &PassListSubmitted,
    ) {
        let Some(recorded_for) = &self.recorded_for else {
            return;
        };
        let recorder = recorder.host_inner();
        let Some(ran) = recorder.start_and_marks_of_the_latest_submission_on_the_machines_clock()
        else {
            return;
        };
        // A node may leave a pass unnamed: it goes by its place among the list's, from 1.
        let names: Vec<Cow<'_, str>> = submitted
            .timed_passes_in_the_order_marked
            .iter()
            .filter_map(|place| {
                let name = self.names_of_the_timed_passes.get(*place)?;
                Some(if name.is_empty() {
                    format!("pass {}", place + 1).into()
                } else {
                    name.into()
                })
            })
            .collect();
        if ran.at_ns.len() == names.len() + 1 {
            recorded_for.record_its_passes(&WhenGraphicsPassesRan {
                queue: if recorder.submits_to_the_compute_queue() {
                    QueueARecordedPassRanOn::Compute
                } else {
                    QueueARecordedPassRanOn::Graphics
                },
                names,
                started_then_finished_at_ns: ran.at_ns,
                clocks_off_by_at_most_ns: ran.off_by_at_most_ns,
            });
        } else {
            tracing::warn!(
                passes = names.len(),
                timestamps = ran.at_ns.len(),
                "a recording lacks the passes of a list whose timestamps are not one for each"
            );
        }
    }
}

impl GpuContext {
    /// Who reads the nodes a thread names as it submits this context's work: a recording of the
    /// project it serves among them while there is one.
    pub(crate) fn who_reads_the_nodes_named(&self) -> WhoReadsTheNodesNamed {
        match &self.performance_recorder {
            Some(recorder) if recorder.a_recording_is_under_way() => {
                WhoReadsTheNodesNamed::TheSubmissionLogAndARecording
            }
            _ => WhoReadsTheNodesNamed::TheSubmissionLogAlone,
        }
    }

    /// The run of the node this thread submits graphics work for, while its project is recorded.
    pub(in crate::core::context::gpu_context) fn recorded_run_this_thread_submits_for(
        &self,
    ) -> Option<RecordedRunGraphicsWorkIsFor> {
        let recorder = self
            .performance_recorder
            .as_ref()
            .filter(|recorder| recorder.a_recording_is_under_way())?;
        let (node_run_id, beat_tick) = the_one_node_this_thread_submits_for()?;
        recorder.recorded_run_graphics_work_is_for(&node_run_id, beat_tick)
    }
}
