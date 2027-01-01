// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The passes of a list, told to the run of the node that submitted it.

use std::borrow::Cow;
use std::sync::Arc;

use super::gpu_times_of_a_pass_list::name_a_pass_is_shown_by;
use super::*;
use crate::core::performance_recording::{QueueARecordedPassRanOn, WhenGraphicsPassesRan};

impl PassListInFlight {
    /// The list's GPU times, `recorder`, which ran it as `submitted`, having completed it. The run
    /// it was submitted for is told them.
    pub(super) fn gpu_times_read_off(
        &mut self,
        recorder: &mut RhiCommandRecorder,
        submitted: &PassListSubmitted,
    ) -> PassListGpuTimes {
        if let Some(submitted_for) = self.submitted_for.take() {
            record_the_passes_of_a_list(
                *submitted_for,
                &self.names_of_the_timed_passes,
                &self.what_the_timed_passes_draw,
                recorder,
                submitted,
            );
        }
        PassListGpuTimes::read_off_the_recorder(
            recorder,
            &self.names_of_the_timed_passes,
            &submitted.timed_passes_in_the_order_marked,
        )
    }
}

/// Record when each pass of a list ran, in the order marked, `submitted_for` its run: `recorder`,
/// which ran it as `submitted`, has completed it. `names_of_the_timed_passes` and
/// `what_the_timed_passes_draw` are the list's. Where
/// the times cannot be told, the submission is counted lost.
pub(super) fn record_the_passes_of_a_list(
    submitted_for: SubmissionForARun,
    names_of_the_timed_passes: &[String],
    what_the_timed_passes_draw: &[Option<Arc<str>>],
    recorder: &RhiCommandRecorder,
    submitted: &PassListSubmitted,
) {
    let recorder = recorder.host_inner();
    let Some(ran) = recorder.start_and_marks_of_the_latest_submission_on_the_machines_clock(
        submitted.submitting.elapsed(),
    ) else {
        return;
    };
    let names: Vec<Cow<'_, str>> = submitted
        .timed_passes_in_the_order_marked
        .iter()
        .filter_map(|place| {
            let name = names_of_the_timed_passes.get(*place)?;
            Some(name_a_pass_is_shown_by(name, *place))
        })
        .collect();
    if ran.at_ns.len() == names.len() + 1 {
        let meshes_counted = if submitted_for.graphics_work().each_mesh {
            recorder.meshes_counted_in_the_latest_submission()
        } else {
            Vec::new()
        };
        submitted_for.record_its_passes(&WhenGraphicsPassesRan {
            queue: if recorder.submits_to_the_compute_queue() {
                QueueARecordedPassRanOn::Compute
            } else {
                QueueARecordedPassRanOn::Graphics
            },
            names,
            what_each_draws: submitted
                .timed_passes_in_the_order_marked
                .iter()
                .map(|place| what_the_timed_passes_draw.get(*place)?.clone())
                .collect(),
            started_then_finished_at_ns: ran.at_ns,
            clocks_off_by_at_most_ns: ran.off_by_at_most_ns,
            work_counted: recorder.work_of_each_pass_of_the_latest_submission(),
            meshes_counted,
            numbers_told: recorder.numbers_told_in_the_latest_submission(),
        });
    } else {
        tracing::warn!(
            passes = names.len(),
            timestamps = ran.at_ns.len(),
            "a recording lacks the passes of a list whose timestamps are not one for each"
        );
    }
}

impl GpuContext {
    /// What records the project this context serves.
    pub(crate) fn recorder_of_its_project(&self) -> Option<&Arc<PerformanceRecorderOfOneProject>> {
        self.performance_recorder.as_ref()
    }
}
