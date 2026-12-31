// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each node of a project did in the last minute, run by run, whether or not the project is
//! recorded.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;

use super::finished_graphics_passes::WhenGraphicsPassesRan;
use super::finished_node_run::{MeasuredNodeRun, TickOfARecordedRun, WhatARecordedTickCounts};
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;

const KEPT_FOR_NS: u64 = Duration::from_secs(60).as_nanos() as u64;

/// How many runs of one node are kept: a minute of one that runs 120 times a second.
const MOST_RUNS_KEPT: usize = 7_200;

/// How long after a run of a node that does graphics work any submission for the run is made.
const SUBMISSIONS_ARE_MADE_WITHIN_NS: u64 = Duration::from_millis(500).as_nanos() as u64;

/// How long the picture of a run waits for the graphics card to finish it.
const LONGEST_WAIT_FOR_ITS_GRAPHICS_NS: u64 = Duration::from_secs(5).as_nanos() as u64;

/// The graphics work of a node on one tick.
#[derive(Debug, Clone, Copy, Default)]
struct GraphicsOfATick {
    noted_at_ns: u64,
    submissions_under_way: u32,
    /// When the last of its passes finished; `None` until the card told of one.
    finished_at_ns: Option<u64>,
    took_ns: u64,
    /// Whether a submission ran whose times the card did not tell.
    is_partly_untimed: bool,
}

impl GraphicsOfATick {
    fn holds_nothing(&self) -> bool {
        self.submissions_under_way == 0 && self.finished_at_ns.is_none() && !self.is_partly_untimed
    }

    fn how_long_it_took_ns(&self) -> Option<u64> {
        (self.submissions_under_way == 0
            && !self.is_partly_untimed
            && self.finished_at_ns.is_some())
        .then_some(self.took_ns)
    }
}

/// The runs of one node, and its graphics work by tick.
#[derive(Debug, Default)]
struct RunsOfANodeLately {
    /// Oldest first.
    runs: VecDeque<MeasuredNodeRun>,
    /// How many runs came before the first of `runs`.
    runs_let_go_of: u64,
    graphics: HashMap<TickOfARecordedRun, GraphicsOfATick>,
}

/// A picture a node finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PictureFinishedLately {
    /// On the machine's monotonic clock.
    pub(crate) finished_at_ns: u64,
    /// The tick of the project's beat, or its step, it is of; `None` for one of no tick of the
    /// project's.
    pub(crate) tick: Option<ProjectTickOfARun>,
}

/// A tick of the project's beat, or a step of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProjectTickOfARun {
    pub(crate) index: i64,
    /// Ticks count anew from each change of the project's beat.
    pub(crate) beat_epoch: u64,
}

impl ProjectTickOfARun {
    fn of(tick: TickOfARecordedRun) -> Option<Self> {
        (tick.counts != WhatARecordedTickCounts::AnIntervalOfItsOwn).then_some(Self {
            index: tick.index,
            beat_epoch: tick.beat_epoch,
        })
    }
}

/// The pictures of a node after those of its first so many runs.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PicturesFinishedLately {
    pub(crate) pictures: Vec<PictureFinishedLately>,
    /// How many more there were whose graphics the card told no times of.
    pub(crate) untimed: u32,
    /// How many of the node's runs these and those before are the pictures of.
    pub(crate) of_its_first_runs: u64,
}

/// What a node did in one tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WhatANodeDidInATick {
    pub(crate) row: RowOfANodeInRecordings,
    pub(crate) runs: u32,
    /// When its first run on the tick began, on the machine's monotonic clock.
    pub(crate) began_at_ns: u64,
    pub(crate) took_ns: u64,
    /// The processor time its thread spent in them, where the platform measures one run.
    pub(crate) processor_time_ns: Option<u64>,
    /// `None` where it had no graphics work, the card is not done with it or told no times of it.
    pub(crate) graphics_time_ns: Option<u64>,
}

/// What each node of one project did in the last minute.
#[derive(Debug, Default)]
pub(crate) struct WhatEachNodeDidLately {
    by_row: Mutex<BTreeMap<RowOfANodeInRecordings, RunsOfANodeLately>>,
    starts_so_far: AtomicU64,
}

impl WhatEachNodeDidLately {
    /// Let go of everything, as the project starts: its ticks count anew.
    pub(super) fn start_over(&self) {
        let mut by_row = self.by_row.lock();
        by_row.clear();
        self.starts_so_far.fetch_add(1, Ordering::Relaxed);
    }

    /// How many times the project started.
    pub(super) fn starts_so_far(&self) -> u64 {
        self.starts_so_far.load(Ordering::Relaxed)
    }

    pub(super) fn note_a_run(&self, row: RowOfANodeInRecordings, ran: MeasuredNodeRun) {
        let mut by_row = self.by_row.lock();
        let node = by_row.entry(row).or_default();
        node.runs.push_back(ran);
        if node.runs.len() > MOST_RUNS_KEPT {
            node.runs.pop_front();
            node.runs_let_go_of += 1;
        }
    }

    /// Note a submission the node of `row` is about to make for its run on `tick`, at `now_ns`.
    pub(super) fn note_a_submission_about_to_be_made(
        &self,
        row: RowOfANodeInRecordings,
        tick: TickOfARecordedRun,
        now_ns: u64,
    ) {
        let mut by_row = self.by_row.lock();
        let of_the_tick = by_row
            .entry(row)
            .or_default()
            .graphics
            .entry(tick)
            .or_default();
        of_the_tick.noted_at_ns = now_ns;
        of_the_tick.submissions_under_way += 1;
    }

    /// Note that a submission noted by [`Self::note_a_submission_about_to_be_made`] is over, having
    /// ended as `ended` says.
    pub(super) fn note_a_submission_is_over(
        &self,
        row: RowOfANodeInRecordings,
        tick: TickOfARecordedRun,
        ended: HowASubmissionEnded,
    ) {
        let mut by_row = self.by_row.lock();
        let Some(node) = by_row.get_mut(&row) else {
            return;
        };
        // Gone where the submission took longer than what is kept.
        let Some(of_the_tick) = node.graphics.get_mut(&tick) else {
            return;
        };
        of_the_tick.submissions_under_way = of_the_tick.submissions_under_way.saturating_sub(1);
        match ended {
            HowASubmissionEnded::RanNothing => {}
            HowASubmissionEnded::Untimed => of_the_tick.is_partly_untimed = true,
            HowASubmissionEnded::Timed {
                finished_at_ns,
                took_ns,
            } => {
                of_the_tick.finished_at_ns = of_the_tick.finished_at_ns.max(Some(finished_at_ns));
                of_the_tick.took_ns += took_ns;
            }
        }
        if of_the_tick.holds_nothing() {
            node.graphics.remove(&tick);
        }
    }

    /// Let go of all that is more than a minute old at `now_ns`.
    pub(super) fn let_go_of_what_is_old(&self, now_ns: u64) {
        let oldest_kept_ns = now_ns.saturating_sub(KEPT_FOR_NS);
        for node in self.by_row.lock().values_mut() {
            let old = node
                .runs
                .iter()
                .take_while(|run| run.finished_at_ns() < oldest_kept_ns)
                .count();
            node.runs.drain(..old);
            node.runs_let_go_of += old as u64;
            node.graphics
                .retain(|_, of_the_tick| of_the_tick.noted_at_ns >= oldest_kept_ns);
        }
    }

    /// The pictures of the node of `row` after those of its first `after_runs` runs, as told at
    /// `now_ns`: up to the first that is not finished yet.
    pub(super) fn pictures_of(
        &self,
        row: RowOfANodeInRecordings,
        after_runs: u64,
        now_ns: u64,
    ) -> PicturesFinishedLately {
        let by_row = self.by_row.lock();
        let Some(node) = by_row.get(&row) else {
            return PicturesFinishedLately {
                of_its_first_runs: after_runs,
                ..PicturesFinishedLately::default()
            };
        };
        node.pictures_after(after_runs, now_ns)
    }

    /// What each node did in the tick `tick`, by when it began.
    pub(super) fn what_ran_in(&self, tick: ProjectTickOfARun) -> Vec<WhatANodeDidInATick> {
        let mut did: Vec<_> = self
            .by_row
            .lock()
            .iter()
            .filter_map(|(row, node)| node.what_it_did_in(*row, tick))
            .collect();
        did.sort_by_key(|node| node.began_at_ns);
        did
    }
}

/// How a submission to the graphics card ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum HowASubmissionEnded {
    /// It was not made, or ran no pass.
    #[default]
    RanNothing,
    /// It ran passes the card told no times of.
    Untimed,
    Timed {
        finished_at_ns: u64,
        took_ns: u64,
    },
}

impl HowASubmissionEnded {
    pub(super) fn as_the_card_told(ran: &WhenGraphicsPassesRan<'_>) -> Self {
        match ran.started_then_finished_at_ns.as_slice() {
            [started_at_ns, .., finished_at_ns] => Self::Timed {
                finished_at_ns: *finished_at_ns,
                took_ns: finished_at_ns.saturating_sub(*started_at_ns),
            },
            _ => Self::RanNothing,
        }
    }
}

impl RunsOfANodeLately {
    fn pictures_after(&self, after_runs: u64, now_ns: u64) -> PicturesFinishedLately {
        let mut finished = PicturesFinishedLately {
            of_its_first_runs: after_runs.max(self.runs_let_go_of),
            ..PicturesFinishedLately::default()
        };
        let first = (finished.of_its_first_runs - self.runs_let_go_of) as usize;
        let tick_before = |place: usize| self.runs.get(place.checked_sub(1)?)?.tick;
        for (place, run) in self.runs.iter().enumerate().skip(first) {
            let finished_ago_ns = now_ns.saturating_sub(run.finished_at_ns());
            let graphics = run.tick.and_then(|tick| self.graphics.get(&tick));
            let finished_at_ns = match graphics {
                Some(graphics)
                    if graphics.submissions_under_way > 0
                        && finished_ago_ns < LONGEST_WAIT_FOR_ITS_GRAPHICS_NS =>
                {
                    break;
                }
                Some(graphics) if graphics.is_partly_untimed => None,
                Some(graphics) => graphics.finished_at_ns,
                None if !self.graphics.is_empty()
                    && finished_ago_ns < SUBMISSIONS_ARE_MADE_WITHIN_NS =>
                {
                    break;
                }
                None => Some(run.finished_at_ns()),
            };
            finished.of_its_first_runs += 1;
            // Two runs on one tick whose graphics work is known by the tick made one picture.
            if graphics.is_some() && tick_before(place) == run.tick {
                continue;
            }
            match finished_at_ns {
                Some(finished_at_ns) => finished.pictures.push(PictureFinishedLately {
                    finished_at_ns,
                    tick: run.tick.and_then(ProjectTickOfARun::of),
                }),
                None => finished.untimed += 1,
            }
        }
        finished
            .pictures
            .sort_by_key(|picture| picture.finished_at_ns);
        finished
    }

    fn what_it_did_in(
        &self,
        row: RowOfANodeInRecordings,
        tick: ProjectTickOfARun,
    ) -> Option<WhatANodeDidInATick> {
        let mut did: Option<WhatANodeDidInATick> = None;
        let on_the_tick =
            |run: &&MeasuredNodeRun| run.tick.and_then(ProjectTickOfARun::of) == Some(tick);
        for run in self.runs.iter().filter(on_the_tick) {
            let did = did.get_or_insert_with(|| WhatANodeDidInATick {
                row,
                runs: 0,
                began_at_ns: run.began_at_ns,
                took_ns: 0,
                processor_time_ns: None,
                graphics_time_ns: run
                    .tick
                    .and_then(|tick| self.graphics.get(&tick)?.how_long_it_took_ns()),
            });
            did.runs += 1;
            did.took_ns += run.elapsed_ns;
            if let Some(processor_time_ns) = run.thread_processor_time_ns {
                *did.processor_time_ns.get_or_insert(0) += processor_time_ns;
            }
        }
        did
    }
}

#[cfg(test)]
mod tests;
