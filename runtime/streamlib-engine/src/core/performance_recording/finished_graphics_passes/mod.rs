// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::borrow::Cow;
use std::sync::{Arc, Weak};
use std::time::Duration;

use streamlib_runtime_client_contract::local_api_wire_contract::WorkOfAGraphicsPass;

use super::finished_engine_work::{EngineWork, FinishedEngineWork};
use super::finished_events_awaiting_their_file::{
    FinishedEventOfARecording, FinishedEventsAwaitingTheirFile,
};
use super::finished_node_run::TickOfARecordedRun;
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use super::what_each_node_did_lately::{HowASubmissionEnded, WhatEachNodeDidLately};
use super::work_counted_in_a_pass::work_of_both;
use crate::core::media_clock::MediaClock;
use crate::vulkan::rhi::MeshCountedInAPass;

/// The queue of the graphics card a node's passes ran on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum QueueARecordedPassRanOn {
    Graphics,
    Compute,
    Transfer,
}

/// One bar of a node's graphics work: a pass, or passes the card timed as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FinishedGraphicsPass {
    pub(super) name: String,
    /// On the machine's monotonic clock.
    pub(super) began_at_ns: u64,
    pub(super) elapsed_ns: u64,
    /// What it did, where the recording knows.
    pub(super) work_counted: Option<WorkOfAGraphicsPass>,
    /// What it drew, each by the name its node calls it, as a JSON array of strings, where the
    /// node said.
    pub(super) draws: Option<Arc<str>>,
}

/// The passes one submission of a node's ran, in the order the card ran them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FinishedGraphicsPasses {
    pub(super) row: RowOfANodeInRecordings,
    pub(super) queue: QueueARecordedPassRanOn,
    /// The tick of the run that submitted them, for a run that had one.
    pub(super) tick: Option<TickOfARecordedRun>,
    pub(super) passes: Vec<FinishedGraphicsPass>,
    /// How far the card's clock may be from the machine's in when each began.
    pub(super) clocks_off_by_at_most_ns: u64,
}

impl FinishedGraphicsPass {
    pub(super) fn finished_at_ns(&self) -> u64 {
        self.began_at_ns + self.elapsed_ns
    }
}

impl FinishedGraphicsPasses {
    pub(super) fn began_at_ns(&self) -> u64 {
        self.passes.first().map_or(0, |pass| pass.began_at_ns)
    }

    pub(super) fn finished_at_ns(&self) -> u64 {
        self.passes
            .last()
            .map_or(0, FinishedGraphicsPass::finished_at_ns)
    }
}

/// When the passes of one submission ran, as the card told it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WhenGraphicsPassesRan<'names> {
    pub(crate) queue: QueueARecordedPassRanOn,
    /// Each pass, in the order the card ran them.
    pub(crate) names: Vec<Cow<'names, str>>,
    /// What each pass drew, as a JSON array of strings; empty where nothing is known of any.
    pub(crate) what_each_draws: Vec<Option<Arc<str>>>,
    /// When the first began and then when each finished, on the machine's monotonic clock.
    pub(crate) started_then_finished_at_ns: Vec<u64>,
    pub(crate) clocks_off_by_at_most_ns: u64,
    /// What each pass did; empty where nothing is known of any.
    pub(crate) work_counted: Vec<WorkOfAGraphicsPass>,
    /// What was counted of each mesh in each pass; empty where no mesh was counted by itself.
    pub(crate) meshes_counted: Vec<Vec<MeshCountedInAPass>>,
}

impl WhenGraphicsPassesRan<'_> {
    /// Each pass from the one before it finishing to its own finishing. One the card tells no time
    /// of its own joins the one before it: an Apple chip times a whole group of draws as one.
    fn as_bars(&self) -> Vec<FinishedGraphicsPass> {
        let mut bars: Vec<FinishedGraphicsPass> = Vec::with_capacity(self.names.len());
        for (place, (name, ran)) in self
            .names
            .iter()
            .zip(self.started_then_finished_at_ns.windows(2))
            .enumerate()
        {
            let work_counted = self.work_counted.get(place).copied();
            let draws = self.what_each_draws.get(place).cloned().flatten();
            let elapsed_ns = ran[1].saturating_sub(ran[0]);
            match bars.last_mut().filter(|_| elapsed_ns == 0) {
                Some(timed_with) => {
                    timed_with.name.push_str(", ");
                    timed_with.name.push_str(name);
                    timed_with.work_counted = timed_with
                        .work_counted
                        .zip(work_counted)
                        .map(|(one, other)| work_of_both(&one, &other));
                    timed_with.draws = match (timed_with.draws.take(), draws) {
                        (Some(one), Some(other)) => Some(both_arrays_as_one(&one, &other)),
                        (one, other) => one.or(other),
                    };
                }
                None => bars.push(FinishedGraphicsPass {
                    name: name.to_string(),
                    began_at_ns: ran[0],
                    elapsed_ns,
                    work_counted,
                    draws,
                }),
            }
        }
        bars
    }
}

/// The JSON arrays `one` and `other`, neither of them empty, one after the other as one.
fn both_arrays_as_one(one: &str, other: &str) -> Arc<str> {
    format!(
        "{},{}",
        one.trim_end_matches(']'),
        other.trim_start_matches('[')
    )
    .into()
}

/// The run of a node graphics work is about to be submitted for, or what a thread does for the node
/// between its runs.
#[derive(Debug, Clone)]
pub(crate) struct RunGraphicsWorkIsFor {
    /// Those of the recording its project is under, where it is under one.
    pub(super) finished_events: Option<Arc<FinishedEventsAwaitingTheirFile>>,
    pub(super) did_lately: Arc<WhatEachNodeDidLately>,
    pub(super) row: RowOfANodeInRecordings,
    pub(super) tick: Option<TickOfARecordedRun>,
}

impl RunGraphicsWorkIsFor {
    /// Whether its project is recorded.
    pub(crate) fn is_recorded(&self) -> bool {
        self.finished_events.is_some()
    }

    /// Whether the recording it is under counts the work of each graphics pass.
    pub(crate) fn counts_the_work_of_passes(&self) -> bool {
        self.finished_events
            .as_ref()
            .is_some_and(|finished_events| finished_events.counts_the_work_of_passes())
    }

    /// Record what `work` answers, which this thread did for the run in the last `elapsed`, where
    /// its project is recorded.
    pub(crate) fn record_engine_work(&self, work: impl FnOnce() -> EngineWork, elapsed: Duration) {
        if let Some(finished_events) = &self.finished_events {
            finished_events.hold(FinishedEventOfARecording::EngineWork(Box::new(
                FinishedEngineWork::finished_now(self.row, self.tick, work(), elapsed),
            )));
        }
    }

    /// The same run, about to make a submission `timed_by` times for its recording alone and, as
    /// that ends, reads. `None` where its project is not recorded.
    pub(crate) fn about_to_submit_timed_by(
        self,
        timed_by: &Weak<impl ReadsTheGraphicsWorkItTimedForARecording + 'static>,
    ) -> Option<SubmissionForARun> {
        let finished_events = self.finished_events.as_ref()?;
        finished_events.have_the_last_submissions_read_by(|| Weak::clone(timed_by) as Weak<_>);
        finished_events
            .await_a_submission_to_the_card()
            .then(|| SubmissionForARun {
                made_for: self,
                is_lost: false,
                noted_as_lately_at_ns: None,
            })
    }

    /// The same run, about to submit passes to the graphics card: its recording, where its project
    /// is under one, waits for that as it ends.
    pub(crate) fn about_to_submit(mut self) -> SubmissionForARun {
        self.finished_events = self
            .finished_events
            .filter(|finished_events| finished_events.await_a_submission_to_the_card());
        let now_ns = MediaClock::now().as_nanos() as u64;
        self.did_lately
            .note_a_submission_about_to_be_made(self.row, self.tick, now_ns);
        SubmissionForARun {
            noted_as_lately_at_ns: Some(now_ns),
            made_for: self,
            is_lost: false,
        }
    }
}

/// Times submissions made for the runs of a recording, and reads the times once they completed.
pub(crate) trait ReadsTheGraphicsWorkItTimedForARecording: Send + Sync {
    /// Record each submission it timed that completes within `at_most`.
    fn read_what_completes_within(&self, at_most: Duration);
}

/// A submission to the graphics card made for a run. A recording, as it ends, waits a little for each
/// of these to be dropped, and counts lost each that is not.
#[derive(Debug)]
pub(crate) struct SubmissionForARun {
    made_for: RunGraphicsWorkIsFor,
    /// Whether it ran passes the recording lacks, were it dropped now.
    is_lost: bool,
    /// When it was noted among what the node did lately, until it is over.
    noted_as_lately_at_ns: Option<u64>,
}

/// Whether the graphics card tells when the passes of a submission ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhetherTheCardTimesASubmission {
    ItDoes,
    ItCannot,
    /// The submission has no pass that is timed on its own.
    ThereIsNothingToTime,
}

impl SubmissionForARun {
    /// Whether the recording that waits for it counts the work of each graphics pass.
    pub(crate) fn counts_the_work_of_passes(&self) -> bool {
        self.made_for.counts_the_work_of_passes()
    }

    /// Whether the recording that waits for it counts each mesh of a pass by itself.
    pub(crate) fn counts_each_mesh(&self) -> bool {
        let finished_events = self.made_for.finished_events.as_ref();
        finished_events.is_some_and(|finished_events| finished_events.counts_each_mesh())
    }

    /// The submission, now with the graphics card: one the card `times` that is dropped before its
    /// passes are recorded is lost.
    pub(crate) fn submitted(mut self, times: WhetherTheCardTimesASubmission) -> Self {
        self.is_lost = times == WhetherTheCardTimesASubmission::ItDoes;
        if times == WhetherTheCardTimesASubmission::ItCannot {
            self.is_over_among_what_was_done_lately(HowASubmissionEnded::Untimed);
        }
        self
    }

    fn is_over_among_what_was_done_lately(&mut self, ended: HowASubmissionEnded) {
        if let Some(noted_at_ns) = self.noted_as_lately_at_ns.take() {
            let made_for = &self.made_for;
            made_for.did_lately.note_a_submission_is_over(
                made_for.row,
                made_for.tick,
                noted_at_ns,
                ended,
            );
        }
    }

    /// Have the recording count the submission lost: it is made without being timed.
    pub(crate) fn count_it_lost(mut self) {
        self.is_lost = true;
    }

    /// Note when the passes of the submission ran, once it completed, and record them where its
    /// project is recorded.
    pub(crate) fn record_its_passes(mut self, ran: &WhenGraphicsPassesRan<'_>) {
        self.is_lost = false;
        self.is_over_among_what_was_done_lately(HowASubmissionEnded::as_the_card_told(ran));
        let Some(finished_events) = &self.made_for.finished_events else {
            return;
        };
        finished_events.add_the_meshes_counted(self.made_for.row, ran);
        let passes = ran.as_bars();
        if !passes.is_empty() {
            finished_events.hold(FinishedEventOfARecording::GraphicsPasses(Box::new(
                FinishedGraphicsPasses {
                    row: self.made_for.row,
                    queue: ran.queue,
                    tick: self.made_for.tick,
                    passes,
                    clocks_off_by_at_most_ns: ran.clocks_off_by_at_most_ns,
                },
            )));
        }
    }
}

impl Drop for SubmissionForARun {
    fn drop(&mut self) {
        self.is_over_among_what_was_done_lately(if self.is_lost {
            HowASubmissionEnded::Untimed
        } else {
            HowASubmissionEnded::RanNothing
        });
        if let Some(finished_events) = &self.made_for.finished_events {
            finished_events.await_no_longer_a_submission_to_the_card(self.is_lost);
        }
    }
}

#[cfg(test)]
mod tests;
