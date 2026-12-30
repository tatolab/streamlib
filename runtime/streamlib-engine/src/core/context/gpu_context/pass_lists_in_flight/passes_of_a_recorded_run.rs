// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The passes of a list in the recording of the project whose node submitted it.

use std::borrow::Cow;

use super::*;
use crate::core::performance_recording::{QueueARecordedPassRanOn, WhenGraphicsPassesRan};

impl PassListInFlight {
    /// The list's GPU times, `recorder`, which ran it as `submitted`, having completed it. The
    /// passes are recorded where it was submitted for a run that is.
    pub(super) fn gpu_times_read_off(
        &mut self,
        recorder: &mut RhiCommandRecorder,
        submitted: &PassListSubmitted,
    ) -> PassListGpuTimes {
        if let Some(recorded_for) = self.recorded_for.take() {
            record_the_passes_of_a_list(
                recorded_for,
                &self.names_of_the_timed_passes,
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

/// Record when each pass of a list ran, in the order marked, `recorded_for` its run: `recorder`,
/// which ran it as `submitted`, has completed it. `names_of_the_timed_passes` are the list's. Where
/// the times cannot be told, the submission is counted lost.
pub(super) fn record_the_passes_of_a_list(
    recorded_for: SubmissionForARecordedRun,
    names_of_the_timed_passes: &[String],
    recorder: &RhiCommandRecorder,
    submitted: &PassListSubmitted,
) {
    let recorder = recorder.host_inner();
    let Some(ran) = recorder.start_and_marks_of_the_latest_submission_on_the_machines_clock(
        submitted.submitting.elapsed(),
    ) else {
        return;
    };
    // A node may leave a pass unnamed: it goes by its place among the list's, from 1.
    let names: Vec<Cow<'_, str>> = submitted
        .timed_passes_in_the_order_marked
        .iter()
        .filter_map(|place| {
            let name = names_of_the_timed_passes.get(*place)?;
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

impl GpuContext {
    /// What records the project this context serves, while it is recorded.
    pub(crate) fn recorder_of_its_project_while_recorded(
        &self,
    ) -> Option<&Arc<PerformanceRecorderOfOneProject>> {
        self.performance_recorder
            .as_ref()
            .filter(|recorder| recorder.a_recording_is_under_way())
    }
}
