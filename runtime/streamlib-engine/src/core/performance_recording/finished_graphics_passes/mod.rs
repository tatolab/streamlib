// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use super::finished_engine_work::{EngineWork, FinishedEngineWork};
use super::finished_events_awaiting_their_file::{
    FinishedEventOfARecording, FinishedEventsAwaitingTheirFile,
};
use super::finished_node_run::TickOfARecordedRun;
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;

/// The queue of the graphics card a node's passes ran on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum QueueARecordedPassRanOn {
    Graphics,
    Compute,
}

/// One bar of a node's graphics work: a pass, or passes the card timed as one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FinishedGraphicsPass {
    pub(super) name: String,
    /// On the machine's monotonic clock.
    pub(super) began_at_ns: u64,
    pub(super) elapsed_ns: u64,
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
    /// When the first began and then when each finished, on the machine's monotonic clock.
    pub(crate) started_then_finished_at_ns: Vec<u64>,
    pub(crate) clocks_off_by_at_most_ns: u64,
}

impl WhenGraphicsPassesRan<'_> {
    /// Each pass from the one before it finishing to its own finishing. One the card tells no time
    /// of its own joins the one before it: an Apple chip times a whole group of draws as one.
    fn as_bars(&self) -> Vec<FinishedGraphicsPass> {
        let mut bars: Vec<FinishedGraphicsPass> = Vec::with_capacity(self.names.len());
        for (name, ran) in self
            .names
            .iter()
            .zip(self.started_then_finished_at_ns.windows(2))
        {
            let elapsed_ns = ran[1].saturating_sub(ran[0]);
            match bars.last_mut().filter(|_| elapsed_ns == 0) {
                Some(timed_with) => {
                    timed_with.name.push_str(", ");
                    timed_with.name.push_str(name);
                }
                None => bars.push(FinishedGraphicsPass {
                    name: name.to_string(),
                    began_at_ns: ran[0],
                    elapsed_ns,
                }),
            }
        }
        bars
    }
}

/// The run graphics work is about to be submitted for, in a project that is recorded.
#[derive(Debug, Clone)]
pub(crate) struct RecordedRunGraphicsWorkIsFor {
    pub(super) finished_events: Arc<FinishedEventsAwaitingTheirFile>,
    pub(super) row: RowOfANodeInRecordings,
    pub(super) tick: Option<TickOfARecordedRun>,
}

impl RecordedRunGraphicsWorkIsFor {
    /// Record `work`, which this thread did for the run in the last `elapsed`.
    pub(crate) fn record_engine_work(&self, work: EngineWork, elapsed: Duration) {
        self.finished_events
            .hold(FinishedEventOfARecording::EngineWork(Box::new(
                FinishedEngineWork::finished_now(self.row, self.tick, work, elapsed),
            )));
    }

    /// The same run, its work now with the graphics card.
    pub(crate) fn submitted(self) -> PassesOfARecordedRunOnTheCard {
        self.finished_events.await_a_submission_on_the_card();
        PassesOfARecordedRunOnTheCard(self)
    }
}

/// The run a submission the graphics card has was made for. The recording, as it ends, waits a
/// little for each of these to be dropped, and counts lost each that is not.
#[derive(Debug)]
pub(crate) struct PassesOfARecordedRunOnTheCard(RecordedRunGraphicsWorkIsFor);

impl PassesOfARecordedRunOnTheCard {
    /// Record the passes of the submission, once it completed.
    pub(crate) fn record_its_passes(&self, ran: &WhenGraphicsPassesRan<'_>) {
        let passes = ran.as_bars();
        if !passes.is_empty() {
            self.0
                .finished_events
                .hold(FinishedEventOfARecording::GraphicsPasses(Box::new(
                    FinishedGraphicsPasses {
                        row: self.0.row,
                        queue: ran.queue,
                        tick: self.0.tick,
                        passes,
                        clocks_off_by_at_most_ns: ran.clocks_off_by_at_most_ns,
                    },
                )));
        }
    }
}

impl Drop for PassesOfARecordedRunOnTheCard {
    fn drop(&mut self) {
        self.0
            .finished_events
            .await_no_longer_a_submission_on_the_card();
    }
}

#[cfg(test)]
mod tests;
