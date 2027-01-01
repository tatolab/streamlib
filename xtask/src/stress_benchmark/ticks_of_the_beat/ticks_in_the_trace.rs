// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The ticks of the beat as a run's trace holds them: each node's answers, what was submitted and
//! waited for on each tick, and the slower node's frames claimed. What the trace lacks is refused
//! by its tick and its node.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

use anyhow::{Context, Result};

use super::super::records::MeasuredWindow;
use super::super::records::frame_program_ticks::{
    FRAME_PROGRAM_TICK_OP, FrameProgramTickAnsweredRecord, HostWaitRecord,
};
use super::queue_submissions_placed::SubmissionsByTick;
use super::{FrameProgramTickRecords, SlowerImport, TickOfTheBeat};

/// How many beats of either end of the window the first and the last tick answered in it may be
/// from it.
const BEATS_FROM_EITHER_END_AT_MOST: f64 = 4.0;

/// The share of its node's ticks an import claims a new version on, at most, when the node it
/// reads is off the beat; one on the beat hands on a frame on nearly every tick.
const TICKS_WITH_A_NEW_VERSION_OFF_THE_BEAT_AT_MOST: f64 = 0.75;

/// How many times its usual gap a slower node may go without a new frame before it is taken to
/// have stopped.
const USUAL_GAPS_WITHOUT_A_FRAME_AT_MOST: i64 = 3;

/// The answers of a run on the beat, by the node and the tick each was on.
struct AnswersByNodeAndTick<'records> {
    by_node: BTreeMap<&'records str, BTreeMap<i64, Vec<&'records FrameProgramTickAnsweredRecord>>>,
}

impl<'records> AnswersByNodeAndTick<'records> {
    fn of(answered: &'records [FrameProgramTickAnsweredRecord]) -> Self {
        let mut by_node: BTreeMap<&str, BTreeMap<i64, Vec<_>>> = BTreeMap::new();
        for answer in answered {
            if let Some(beat_tick) = answer.beat_tick {
                let ticks = by_node.entry(&answer.node).or_default();
                ticks.entry(beat_tick).or_default().push(answer);
            }
        }
        Self { by_node }
    }

    /// The tick a wait `node`, a node on the beat, made at `host_ns` in a request of its own holds
    /// up, as the request does not say: the next one the node answers, or for a node that answers
    /// none after it, the newest any node had answered.
    fn tick_a_request_holds_up(&self, node: &str, host_ns: u64) -> Option<i64> {
        let next_of_the_node = self
            .by_node
            .get(node)
            .into_iter()
            .flatten()
            .find(|(_, answers)| answers.iter().any(|answer| answer.host_ns >= host_ns))
            .map(|(beat_tick, _)| *beat_tick);
        next_of_the_node.or_else(|| {
            self.by_node
                .values()
                .filter_map(|ticks| newest_answered(ticks, host_ns))
                .max()
        })
    }

    /// The tick each of `waits` of a node on the beat blocked an engine thread on, and the
    /// longest there, in milliseconds. A frame program tick's is logged once the tick is
    /// answered, so it is of the node's latest; any other is of the request it is made for.
    fn longest_wait_on_each_tick(
        &self,
        waits: &[HostWaitRecord],
        off_the_beat: &BTreeSet<&str>,
    ) -> BTreeMap<i64, f64> {
        let mut longest_on_each: BTreeMap<i64, f64> = BTreeMap::new();
        for wait in waits {
            if off_the_beat.contains(wait.node.as_str()) {
                continue;
            }
            let waited_on = if wait.op == FRAME_PROGRAM_TICK_OP {
                self.by_node
                    .get(wait.node.as_str())
                    .and_then(|ticks| newest_answered(ticks, wait.host_ns))
            } else {
                self.tick_a_request_holds_up(&wait.node, wait.host_ns)
            };
            if let Some(beat_tick) = waited_on {
                let longest = longest_on_each.entry(beat_tick).or_default();
                *longest = longest.max(wait.waited_ms);
            }
        }
        longest_on_each
    }
}

/// The newest of a node's `ticks` answered by `host_ns`.
fn newest_answered(
    ticks: &BTreeMap<i64, Vec<&FrameProgramTickAnsweredRecord>>,
    host_ns: u64,
) -> Option<i64> {
    ticks
        .iter()
        .rfind(|(_, answers)| answers.iter().any(|answer| answer.host_ns <= host_ns))
        .map(|(beat_tick, _)| *beat_tick)
}

/// The ticks of the beat from the first answered in `window` to the last; refused when they don't
/// reach both its ends, or a node not named `off_the_beat` was answered in it on no tick.
pub(super) fn ticks_measured(
    answered: &[FrameProgramTickAnsweredRecord],
    off_the_beat: &BTreeSet<&str>,
    window: &MeasuredWindow,
    beat_interval_ms: f64,
) -> Result<RangeInclusive<i64>> {
    let mut in_the_window: Vec<(u64, i64)> = Vec::new();
    for answer in window.select(answered) {
        if off_the_beat.contains(answer.node.as_str()) {
            continue;
        }
        let beat_tick = answer.beat_tick.with_context(|| {
            format!(
                "the node {} was answered on no tick of the beat in the measured window, and the \
                 stress set does not name its type off the beat",
                answer.node
            )
        })?;
        in_the_window.push((answer.host_ns, beat_tick));
    }
    let (Some((first_ns, first_tick)), Some((last_ns, last_tick))) =
        (in_the_window.iter().min(), in_the_window.iter().max())
    else {
        anyhow::bail!(
            "the trace holds no \"a frame program's tick is answered\" in the measured window: \
             this runtime writes none, or no node on the beat runs a frame program"
        );
    };
    for (away_ns, end) in [
        (first_ns - window.start_ns(), "begins"),
        (window.end_ns() - last_ns, "ends"),
    ] {
        let beats_away = away_ns as f64 / 1e6 / beat_interval_ms;
        anyhow::ensure!(
            beats_away <= BEATS_FROM_EITHER_END_AT_MOST,
            "no tick is answered for {beats_away:.0} beats from where the measured window {end}"
        );
    }
    Ok(*first_tick..=*last_tick)
}

/// Every import on the beat that claimed at least two versions in the run, and on the `measured`
/// ticks a new one on at most [`TICKS_WITH_A_NEW_VERSION_OFF_THE_BEAT_AT_MOST`] of those its node
/// answered: a slower node's. Refused when none did, or when one's node stopped handing on frames
/// for some of the `measured` ticks.
pub(super) fn the_slower_imports(
    answered: &[FrameProgramTickAnsweredRecord],
    measured: &RangeInclusive<i64>,
) -> Result<Vec<SlowerImport>> {
    let mut measured_ticks_of_each_node: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    let mut versions_of_each_import: BTreeMap<SlowerImport, BTreeMap<&str, i64>> = BTreeMap::new();
    for record in answered {
        let Some(beat_tick) = record.beat_tick else {
            continue;
        };
        if measured.contains(&beat_tick) {
            measured_ticks_of_each_node
                .entry(&record.node)
                .or_default()
                .insert(beat_tick);
        }
        for claimed in &record.imported_versions_claimed {
            versions_of_each_import
                .entry(import_of(record, claimed.import))
                .or_default()
                .entry(&claimed.surface_id)
                .or_insert(beat_tick);
        }
    }
    let mut slower = Vec::new();
    for (import, versions) in versions_of_each_import {
        let first_claimed_on: BTreeSet<i64> = versions.into_values().collect();
        let ticks_of_its_node = measured_ticks_of_each_node
            .get(import.reader.as_str())
            .map_or(0, BTreeSet::len);
        if first_claimed_on.len() >= 2
            && ticks_of_its_node > 0
            && first_claimed_on.range(measured.clone()).count() as f64
                <= TICKS_WITH_A_NEW_VERSION_OFF_THE_BEAT_AT_MOST * ticks_of_its_node as f64
        {
            refuse_a_slower_node_that_stops(&import, &first_claimed_on, measured)?;
            slower.push(import);
        }
    }
    anyhow::ensure!(
        !slower.is_empty(),
        "no node on the beat claimed a slower node's frames, so there is no slower node to read \
         the ticks against"
    );
    Ok(slower)
}

/// Refuse the slower node `import` reads, a new frame of which is first claimed on each of
/// `first_claimed_on`, when it hands on none for more than
/// [`USUAL_GAPS_WITHOUT_A_FRAME_AT_MOST`] of its usual gap within `measured`.
fn refuse_a_slower_node_that_stops(
    import: &SlowerImport,
    first_claimed_on: &BTreeSet<i64>,
    measured: &RangeInclusive<i64>,
) -> Result<()> {
    let gaps_between = |ticks: &[i64]| -> Vec<(i64, i64)> {
        ticks
            .windows(2)
            .map(|pair| (pair[1] - pair[0], pair[0]))
            .collect()
    };
    let mut gaps_of_the_run = gaps_between(&Vec::from_iter(first_claimed_on.iter().copied()));
    gaps_of_the_run.sort_unstable();
    let (usual_gap, _) = gaps_of_the_run[gaps_of_the_run.len() / 2];
    let mut within = vec![*measured.start()];
    within.extend(first_claimed_on.range(measured.clone()));
    within.push(*measured.end());
    if let Some((gap, since)) = gaps_between(&within)
        .into_iter()
        .find(|(gap, _)| *gap > usual_gap * USUAL_GAPS_WITHOUT_A_FRAME_AT_MOST)
    {
        anyhow::bail!(
            "the slower node that import {} of program {} of the node {} reads stops: no new \
             frame of it is claimed for {gap} ticks from tick {since} of the beat, and one comes \
             about every {usual_gap}",
            import.import,
            import.program_id,
            import.reader
        );
    }
    Ok(())
}

/// The import at `import` of the program `record` is of.
fn import_of(record: &FrameProgramTickAnsweredRecord, import: u64) -> SlowerImport {
    SlowerImport {
        reader: record.node.clone(),
        program_id: record.program_id,
        import,
    }
}

/// The tick each claim on a frame claimed through one of `slower_imports` was made on, over the
/// whole run and by every program and import.
pub(super) fn claims_on_the_slower_frames<'records>(
    answered: &'records [FrameProgramTickAnsweredRecord],
    slower_imports: &[SlowerImport],
) -> BTreeMap<&'records str, Vec<Option<i64>>> {
    let every_claim = || {
        answered.iter().flat_map(|record| {
            record
                .imported_versions_claimed
                .iter()
                .map(move |claimed| (record, claimed))
        })
    };
    let mut claimed_on: BTreeMap<&str, Vec<Option<i64>>> = every_claim()
        .filter(|(record, claimed)| slower_imports.contains(&import_of(record, claimed.import)))
        .map(|(_, claimed)| (claimed.surface_id.as_str(), Vec::new()))
        .collect();
    for (record, claimed) in every_claim() {
        if let Some(ticks) = claimed_on.get_mut(claimed.surface_id.as_str()) {
            ticks.push(record.beat_tick);
        }
    }
    claimed_on
}

/// Each of the `measured` ticks; refused when a node with one of them lacks another, or when a
/// tick that ran is in no submission and the log can't show it made none.
pub(super) fn each_tick(
    records: &FrameProgramTickRecords,
    off_the_beat: &BTreeSet<&str>,
    slower_imports: &[SlowerImport],
    measured: &RangeInclusive<i64>,
) -> Result<Vec<TickOfTheBeat>> {
    let mut answered = AnswersByNodeAndTick::of(&records.answered);
    let longest_waits = answered.longest_wait_on_each_tick(&records.waits, off_the_beat);
    let mut submissions = SubmissionsByTick::of(&records.submissions, off_the_beat);
    answered
        .by_node
        .retain(|_, ticks| ticks.range(measured.clone()).next().is_some());
    let mut each_tick = Vec::new();
    for beat_tick in measured.clone() {
        let made = submissions
            .of_each_tick
            .remove(&beat_tick)
            .unwrap_or_default();
        let the_log_may_lack_one = made.the_log_may_lack_one();
        let mut tick = TickOfTheBeat {
            beat_tick,
            queue_submissions_naming_the_tick: made.naming_the_tick,
            queue_submissions_naming_no_tick: made.naming_no_tick,
            queue_submissions_off_the_beat: made.off_the_beat,
            submitted_nothing: Vec::new(),
            answered_after_ms: 0.0,
            longest_wait_on_the_gpu_ms: longest_waits.get(&beat_tick).copied().unwrap_or_default(),
            not_run: Vec::new(),
            versions_still_written: Vec::new(),
        };
        for (node, ticks) in &answered.by_node {
            let answers = ticks.get(&beat_tick).with_context(|| {
                format!("the trace lacks tick {beat_tick} of the beat of the node {node}")
            })?;
            for answer in answers {
                let answered_after_ms = answer.answered_after_us as f64 / 1e3;
                tick.answered_after_ms = tick.answered_after_ms.max(answered_after_ms);
                if !answer.ran() {
                    tick.not_run.push(format!("{node} {}", answer.outcome));
                } else if !made.nodes.contains(node) {
                    anyhow::ensure!(
                        !the_log_may_lack_one && submissions.surround(beat_tick),
                        "the trace lacks the queue submission of tick {beat_tick} of the beat of \
                         the node {node}"
                    );
                    tick.submitted_nothing.push((*node).to_owned());
                }
                for read in &answer.imported_versions_still_written {
                    if slower_imports.contains(&import_of(answer, read.import)) {
                        tick.versions_still_written.push(read.surface_id.clone());
                    }
                }
            }
        }
        each_tick.push(tick);
    }
    Ok(each_tick)
}
