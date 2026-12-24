// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each queue submission placed on the ticks of the beat it counts against.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

use super::super::records::frame_program_ticks::QueueSubmissionRecord;

/// What a submission that names nobody is counted under.
const UNNAMED: &str = "unnamed";

/// What a submission the log has no line of, by the numbers the lines around it carry, is counted
/// under.
const MISSING_FROM_THE_LOG: &str = "missing from the log";

/// The submissions placed on one tick of the beat.
#[derive(Default)]
pub(super) struct SubmissionsOfATick<'records> {
    pub(super) naming_the_tick: u64,
    /// Those that can belong to the tick and name none: by the nodes on the beat that asked for
    /// them, or as unnamed or missing from the log.
    pub(super) naming_no_tick: BTreeMap<String, u64>,
    /// Those only nodes off the beat asked for, by their names.
    pub(super) off_the_beat: BTreeMap<String, u64>,
    /// The nodes whose work on the tick they carry.
    pub(super) nodes: BTreeSet<&'records str>,
}

impl SubmissionsOfATick<'_> {
    /// Whether the log lacks a submission that can belong to the tick.
    pub(super) fn the_log_may_lack_one(&self) -> bool {
        self.naming_no_tick.contains_key(MISSING_FROM_THE_LOG)
    }
}

/// Every submission of a run, on the ticks it counts against.
pub(super) struct SubmissionsByTick<'records> {
    pub(super) of_each_tick: BTreeMap<i64, SubmissionsOfATick<'records>>,
    /// From the first tick a submission carries work of to the last.
    carried: Option<RangeInclusive<i64>>,
}

impl<'records> SubmissionsByTick<'records> {
    /// `submissions` placed, in the order of their numbers. One that names ticks is on each. One
    /// that names none, whether a node on the beat asked for it, it names nobody or the log lacks
    /// it, can belong to any tick from the one submitted before it to the one submitted after, so
    /// it counts against each. One that only nodes `off_the_beat` asked for is beside the newest
    /// tick submitted before it.
    pub(super) fn of(
        submissions: &'records [QueueSubmissionRecord],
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
        let mut naming_no_tick: BTreeMap<String, u64> = BTreeMap::new();
        for submission in in_order {
            if let Some(before) = number_before.replace(submission.number) {
                let missing = submission.number.saturating_sub(before + 1);
                if missing > 0 {
                    *naming_no_tick
                        .entry(MISSING_FROM_THE_LOG.to_owned())
                        .or_default() += missing;
                }
            }
            if let Some(ticks) = placed.place_on_the_ticks_it_names(submission) {
                let around = spanning(ticks_before.replace(ticks.clone()), ticks);
                placed.count_against_each(around, std::mem::take(&mut naming_no_tick));
                continue;
            }
            let (off, on): (Vec<&str>, Vec<&str>) = submission
                .carries
                .iter()
                .map(|(node, _)| node.as_str())
                .partition(|node| off_the_beat.contains(node));
            if !on.is_empty() || off.is_empty() {
                let asked_for_by = if on.is_empty() {
                    UNNAMED.to_owned()
                } else {
                    on.join(" and ")
                };
                *naming_no_tick.entry(asked_for_by).or_default() += 1;
            } else if let Some(carried) = &placed.carried {
                let newest = *carried.end();
                let beside = &mut placed.on(newest).off_the_beat;
                *beside.entry(off.join(" and ")).or_default() += 1;
            }
        }
        if let Some(ticks) = ticks_before {
            placed.count_against_each(ticks, naming_no_tick);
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
            self.on(*beat_tick).naming_the_tick += 1;
        }
        let named = *ticks.first()?..=*ticks.last()?;
        self.carried = Some(spanning(self.carried.take(), named.clone()));
        Some(named)
    }

    /// Count the submissions `naming_no_tick` against each of `ticks`.
    fn count_against_each(
        &mut self,
        ticks: RangeInclusive<i64>,
        naming_no_tick: BTreeMap<String, u64>,
    ) {
        if naming_no_tick.is_empty() {
            return;
        }
        for beat_tick in ticks {
            let on_the_tick = &mut self.on(beat_tick).naming_no_tick;
            for (asked_for_by, count) in &naming_no_tick {
                *on_the_tick.entry(asked_for_by.clone()).or_default() += count;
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
