// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long the GPU spent on a pass list and on each of its passes, read from
//! the timestamps its recording wrote.

use std::borrow::Cow;
use std::time::Duration;

use crate::vulkan::rhi::RhiCommandRecorder;

/// How long the GPU spent on a completed pass list.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PassListGpuTimes {
    /// How long the GPU spent on each pass timed on its own, by the name its
    /// declaration gave it and in the list's order, read from a timestamp the
    /// recording writes after each: from the one recorded before it
    /// finishing, or the recording starting, to this one finishing, so a
    /// pass's barriers, and a clear recorded ahead of it, count as its own.
    /// `None` when the queue writes no timestamps.
    pub(crate) gpu_time_of_each_pass: Option<Vec<GpuTimeOfAPass>>,
    /// How long the GPU spent on the batch's whole submission, from its
    /// recording's first timestamp to its last. `None` when the queue writes
    /// no timestamps.
    pub(crate) gpu_execution: Option<Duration>,
}

/// How long the GPU spent on one pass timed on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GpuTimeOfAPass {
    /// Its place among the list's passes timed on their own, in the list's
    /// order.
    pub(crate) place: usize,
    /// The name its declaration gave it.
    pub(crate) name: String,
    pub(crate) time: Duration,
}

impl GpuTimeOfAPass {
    /// The name the pass is shown by.
    pub(crate) fn name_shown(&self) -> Cow<'_, str> {
        name_a_pass_is_shown_by(&self.name, self.place)
    }
}

/// What the pass at `place` in its list is shown by, `name` being what its declaration gave it: a
/// node may leave a pass unnamed, and it goes by its place, from 1.
pub(super) fn name_a_pass_is_shown_by(name: &str, place: usize) -> Cow<'_, str> {
    if name.is_empty() {
        format!("pass {}", place + 1).into()
    } else {
        name.into()
    }
}

impl PassListGpuTimes {
    pub(super) fn of_a_batch_of_nothing() -> Self {
        Self {
            gpu_time_of_each_pass: Some(Vec::new()),
            gpu_execution: Some(Duration::ZERO),
        }
    }

    /// The times the completed recording of the passes named `pass_names`
    /// wrote on `recorder`, each mark following the pass of them at its place
    /// in `places_in_the_order_marked`.
    pub(super) fn read_off_the_recorder(
        recorder: &mut RhiCommandRecorder,
        pass_names: &[String],
        places_in_the_order_marked: &[usize],
    ) -> Self {
        Self {
            gpu_time_of_each_pass: recorder
                .gpu_times_between_the_latest_submissions_marks()
                .filter(|times| times.len() == places_in_the_order_marked.len())
                .map(|times| {
                    each_pass_with_its_time(pass_names, places_in_the_order_marked, times)
                }),
            gpu_execution: recorder.gpu_time_of_the_latest_submission(),
        }
    }
}

/// Each pass of `pass_names` that was marked with its time of `times`, the
/// marks following the passes at `places_in_the_order_marked`, back in the
/// order the list holds them.
pub(super) fn each_pass_with_its_time(
    pass_names: &[String],
    places_in_the_order_marked: &[usize],
    times: Vec<Duration>,
) -> Vec<GpuTimeOfAPass> {
    let mut of_each_pass: Vec<GpuTimeOfAPass> = places_in_the_order_marked
        .iter()
        .zip(times)
        .filter_map(|(&place, time)| {
            Some(GpuTimeOfAPass {
                place,
                name: pass_names.get(place)?.clone(),
                time,
            })
        })
        .collect();
    of_each_pass.sort_by_key(|timed| timed.place);
    of_each_pass
}
