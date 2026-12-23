// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each queue submission placed on the ticks of the beat it counts against.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

use super::super::records::frame_program_ticks::QueueSubmissionRecord;
use super::ticks_in_the_trace::AnswersByNodeAndTick;

/// The submissions placed on one tick of the beat.
#[derive(Default)]
pub(super) struct SubmissionsOfATick<'records> {
    /// Those that carry a node's work on the tick, or that a node on the beat asked for.
    pub(super) on_the_beat: u64,
    pub(super) naming_nobody: u64,
    /// Those the log has no line of, by the numbers the lines around them carry.
    pub(super) missing: u64,
    /// Those only nodes off the beat asked for, by their names.
    pub(super) off_the_beat: BTreeMap<String, u64>,
    /// The nodes whose work on the tick they carry.
    pub(super) nodes: BTreeSet<&'records str>,
}

/// Every submission of a run, on the ticks it counts against.
pub(super) struct SubmissionsByTick<'records> {
    pub(super) of_each_tick: BTreeMap<i64, SubmissionsOfATick<'records>>,
    /// From the first tick a submission carries work of to the last.
    carried: Option<RangeInclusive<i64>>,
}

impl<'records> SubmissionsByTick<'records> {
    /// `submissions` placed, in the order of their numbers. One that names ticks is on each. One
    /// a node on the beat asked for with no tick named is on the tick of that request. One that
    /// names nobody, or that the log lacks, can belong to any tick from the one submitted before
    /// it to the one submitted after, so it counts against each. One that only nodes
    /// `off_the_beat` asked for is beside the newest tick submitted before it.
    pub(super) fn of(
        submissions: &'records [QueueSubmissionRecord],
        answered: &AnswersByNodeAndTick<'_>,
        off_the_beat: &BTreeSet<&str>,
    ) -> Self {
        let mut in_order: Vec<&QueueSubmissionRecord> = submissions.iter().collect();
        in_order.sort_by_key(|submission| submission.number);
        let mut placed = Self {
            of_each_tick: BTreeMap::new(),
            carried: None,
        };
        let mut ticks_before: Option<RangeInclusive<i64>> = None;
        let mut number_before: Option<u64> = None;
        let (mut naming_nobody, mut missing) = (0, 0);
        for submission in in_order {
            if let Some(before) = number_before.replace(submission.number) {
                missing += submission.number.saturating_sub(before + 1);
            }
            if let Some(ticks) = placed.place_on_the_ticks_it_names(submission) {
                let around = spanning(ticks_before.replace(ticks.clone()), ticks);
                placed.count_against_each(around, &mut naming_nobody, &mut missing);
                continue;
            }
            let asked_for_by = |is_off_the_beat: bool| {
                submission
                    .carries
                    .iter()
                    .map(|(node, _)| node.as_str())
                    .filter(move |node| off_the_beat.contains(node) == is_off_the_beat)
            };
            if submission.carries.is_empty() {
                naming_nobody += 1;
            } else if let Some(node) = asked_for_by(false).next() {
                if let Some(beat_tick) = answered.tick_of_a_request(node, submission.host_ns) {
                    placed.on(beat_tick).on_the_beat += 1;
                }
            } else if let Some(carried) = &placed.carried {
                let newest = *carried.end();
                let nodes = Vec::from_iter(asked_for_by(true)).join(" and ");
                *placed.on(newest).off_the_beat.entry(nodes).or_default() += 1;
            }
        }
        if let Some(ticks) = ticks_before {
            placed.count_against_each(ticks, &mut naming_nobody, &mut missing);
        }
        placed
    }

    /// Whether ticks on both sides of `beat_tick` are submitted, so a submission of it would be
    /// among the lines or the numbers missing from them.
    pub(super) fn surround(&self, beat_tick: i64) -> bool {
        self.carried
            .as_ref()
            .is_some_and(|carried| *carried.start() < beat_tick && beat_tick < *carried.end())
    }

    fn on(&mut self, beat_tick: i64) -> &mut SubmissionsOfATick<'records> {
        self.of_each_tick.entry(beat_tick).or_default()
    }

    /// Place `submission` on each tick it names, answering the first to the last of them.
    fn place_on_the_ticks_it_names(
        &mut self,
        submission: &'records QueueSubmissionRecord,
    ) -> Option<RangeInclusive<i64>> {
        let mut ticks = BTreeSet::new();
        for (node, beat_tick) in &submission.carries {
            if let Some(beat_tick) = *beat_tick {
                ticks.insert(beat_tick);
                self.on(beat_tick).nodes.insert(node);
            }
        }
        for beat_tick in &ticks {
            self.on(*beat_tick).on_the_beat += 1;
        }
        let named = *ticks.first()?..=*ticks.last()?;
        self.carried = Some(spanning(self.carried.take(), named.clone()));
        Some(named)
    }

    /// Count `naming_nobody` and `missing` submissions against each of `ticks`, leaving none of
    /// either to count.
    fn count_against_each(
        &mut self,
        ticks: RangeInclusive<i64>,
        naming_nobody: &mut u64,
        missing: &mut u64,
    ) {
        let (naming_nobody, missing) = (std::mem::take(naming_nobody), std::mem::take(missing));
        if naming_nobody + missing > 0 {
            for beat_tick in ticks {
                let on_the_tick = self.on(beat_tick);
                on_the_tick.naming_nobody += naming_nobody;
                on_the_tick.missing += missing;
            }
        }
    }
}

/// From the earlier start of `before` and `ticks` to the later end.
fn spanning(
    before: Option<RangeInclusive<i64>>,
    ticks: RangeInclusive<i64>,
) -> RangeInclusive<i64> {
    match before {
        Some(before) => *before.start().min(ticks.start())..=*before.end().max(ticks.end()),
        None => ticks,
    }
}
