// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The ticks of the beat as a run's trace holds them: each node's answers, the submissions made
//! for each tick, and the slower node's frames claimed. What the trace lacks is refused by its
//! tick and its node.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

use anyhow::{Context, Result};

use super::super::records::MeasuredWindow;
use super::super::records::frame_program_ticks::{
    FrameProgramTickAnsweredRecord, FrameProgramTickWaitRecord, QueueSubmissionRecord,
};
use super::{FrameProgramTickRecords, SlowerImport, TickOfTheBeat};

/// How many beats of either end of the window the first and the last tick answered in it may be
/// from it.
const BEATS_FROM_EITHER_END_AT_MOST: f64 = 4.0;

/// The answers of the run, by the node and the tick of the beat each was on.
type AnswersByNodeAndTick<'records> =
    BTreeMap<&'records str, BTreeMap<i64, Vec<&'records FrameProgramTickAnsweredRecord>>>;

/// The first and the last tick answered in `window`; `None` when none was.
fn first_and_last_answered<'records>(
    answered: &'records [FrameProgramTickAnsweredRecord],
    window: &MeasuredWindow,
) -> Option<[&'records FrameProgramTickAnsweredRecord; 2]> {
    let in_the_window = window.select(answered);
    Some([
        in_the_window
            .iter()
            .copied()
            .min_by_key(|answer| answer.host_ns)?,
        in_the_window
            .iter()
            .copied()
            .max_by_key(|answer| answer.host_ns)?,
    ])
}

/// The ticks of the beat from the first answered in `window` to the last; refused when they don't
/// reach both its ends, or a node was answered in it on no tick of the beat.
pub(super) fn ticks_measured(
    answered: &[FrameProgramTickAnsweredRecord],
    window: &MeasuredWindow,
    beat_interval_ms: f64,
) -> Result<RangeInclusive<i64>> {
    let on_the_beat = |answer: &FrameProgramTickAnsweredRecord| {
        answer.beat_tick.with_context(|| {
            format!(
                "the node {} was answered on no tick of the beat in the measured window",
                answer.node_run_id
            )
        })
    };
    for answer in window.select(answered) {
        on_the_beat(answer)?;
    }
    let [first, last] = first_and_last_answered(answered, window).context(
        "the trace holds no \"a frame program's tick is answered\" in the measured window: this \
         runtime writes none, or no node runs a frame program",
    )?;
    for (away_ns, end) in [
        (first.host_ns - window.start_ns(), "begins"),
        (window.end_ns() - last.host_ns, "ends"),
    ] {
        let beats_away = away_ns as f64 / 1e6 / beat_interval_ms;
        anyhow::ensure!(
            beats_away <= BEATS_FROM_EITHER_END_AT_MOST,
            "no tick is answered for {beats_away:.0} beats from where the measured window {end}"
        );
    }
    Ok(on_the_beat(first)?..=on_the_beat(last)?)
}

/// Every import on the beat that claimed at least two versions in `window`, and no more than one
/// for every two ticks of its node there: a slower node's. Refused when none did.
pub(super) fn the_slower_imports(
    answered: &[FrameProgramTickAnsweredRecord],
    window: &MeasuredWindow,
) -> Result<Vec<SlowerImport>> {
    let mut ticks_of_each_node: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    let mut versions_of_each_import: BTreeMap<SlowerImport, BTreeSet<&str>> = BTreeMap::new();
    for record in window.select(answered) {
        ticks_of_each_node
            .entry(&record.node_run_id)
            .or_default()
            .extend(record.beat_tick);
        for claimed in &record.imported_versions_claimed {
            versions_of_each_import
                .entry(import_of(record, claimed.import))
                .or_default()
                .insert(&claimed.surface_id);
        }
    }
    let slower: Vec<SlowerImport> = versions_of_each_import
        .into_iter()
        .filter(|(import, versions)| {
            versions.len() >= 2
                && versions.len() * 2 <= ticks_of_each_node[import.reader.as_str()].len()
        })
        .map(|(import, _)| import)
        .collect();
    anyhow::ensure!(
        !slower.is_empty(),
        "no node on the beat claimed a slower node's frames in the measured window, so there is \
         no slower node to read the ticks against"
    );
    Ok(slower)
}

/// The import at `import` of the program `record` is of.
fn import_of(record: &FrameProgramTickAnsweredRecord, import: u64) -> SlowerImport {
    SlowerImport {
        reader: record.node_run_id.clone(),
        program_id: record.program_id,
        import,
    }
}

/// The ticks each frame claimed through one of `slower_imports` was claimed on, over the whole
/// run and by every program and import; refused when one was claimed on no tick of the beat.
pub(super) fn claims_on_the_slower_frames<'records>(
    answered: &'records [FrameProgramTickAnsweredRecord],
    slower_imports: &[SlowerImport],
) -> Result<BTreeMap<&'records str, Vec<i64>>> {
    let every_claim = || {
        answered.iter().flat_map(|record| {
            record
                .imported_versions_claimed
                .iter()
                .map(move |claimed| (record, claimed))
        })
    };
    let mut claimed_on: BTreeMap<&str, Vec<i64>> = every_claim()
        .filter(|(record, claimed)| slower_imports.contains(&import_of(record, claimed.import)))
        .map(|(_, claimed)| (claimed.surface_id.as_str(), Vec::new()))
        .collect();
    for (record, claimed) in every_claim() {
        if let Some(ticks) = claimed_on.get_mut(claimed.surface_id.as_str()) {
            ticks.push(record.beat_tick.with_context(|| {
                format!(
                    "{} claimed {} on no tick of the beat",
                    record.node_run_id, claimed.surface_id
                )
            })?);
        }
    }
    Ok(claimed_on)
}

/// The submissions placed on one tick of the beat.
#[derive(Default)]
struct SubmissionsOfATick<'records> {
    on_the_beat: u64,
    naming_nobody: u64,
    off_the_beat: BTreeMap<String, u64>,
    /// The nodes whose work on the tick they carry.
    nodes: BTreeSet<&'records str>,
}

/// `submissions`, in the queue's order, on each tick they carry work of, or else on the newest
/// submitted before them; one before every tick is on none.
fn submissions_of_each_tick(
    submissions: &[QueueSubmissionRecord],
) -> BTreeMap<i64, SubmissionsOfATick<'_>> {
    let mut of_each_tick: BTreeMap<i64, SubmissionsOfATick<'_>> = BTreeMap::new();
    let mut newest = None;
    for submission in submissions {
        let mut ticks = BTreeSet::new();
        for (node, beat_tick) in &submission.carries {
            if let Some(beat_tick) = *beat_tick {
                ticks.insert(beat_tick);
                let on_the_tick = of_each_tick.entry(beat_tick).or_default();
                on_the_tick.nodes.insert(node);
            }
        }
        for beat_tick in &ticks {
            of_each_tick.entry(*beat_tick).or_default().on_the_beat += 1;
        }
        newest = newest.max(ticks.last().copied());
        if let Some(newest) = newest
            && ticks.is_empty()
        {
            let on_the_newest = of_each_tick.entry(newest).or_default();
            match submission.carries.first() {
                Some((node, _)) => {
                    *on_the_newest.off_the_beat.entry(node.clone()).or_default() += 1;
                }
                None => on_the_newest.naming_nobody += 1,
            }
        }
    }
    of_each_tick
}

/// Each of the `measured` ticks; refused when a node with one of them lacks another, or a tick of
/// one that ran is in no submission.
pub(super) fn each_tick(
    records: &FrameProgramTickRecords,
    slower_imports: &[SlowerImport],
    measured: &RangeInclusive<i64>,
) -> Result<Vec<TickOfTheBeat>> {
    let mut answered = AnswersByNodeAndTick::new();
    for answer in &records.answered {
        if let Some(beat_tick) = answer.beat_tick {
            let ticks = answered.entry(&answer.node_run_id).or_default();
            ticks.entry(beat_tick).or_default().push(answer);
        }
    }
    let blocked = blocked_on_the_gpu_on_each_tick(&answered, &records.waits);
    answered.retain(|_, ticks| ticks.range(measured.clone()).next().is_some());
    let mut submissions = submissions_of_each_tick(&records.submissions);
    let mut each_tick = Vec::new();
    for beat_tick in measured.clone() {
        let made = submissions.remove(&beat_tick).unwrap_or_default();
        let mut tick = TickOfTheBeat {
            beat_tick,
            queue_submissions_on_the_beat: made.on_the_beat,
            queue_submissions_naming_nobody: made.naming_nobody,
            queue_submissions_off_the_beat: made.off_the_beat,
            answered_after_ms: 0.0,
            blocked_on_the_gpu_ms: blocked.get(&beat_tick).copied().unwrap_or_default(),
            not_run: Vec::new(),
            versions_still_written: Vec::new(),
        };
        for (node, ticks) in &answered {
            let answers = ticks.get(&beat_tick).with_context(|| {
                format!("the trace lacks tick {beat_tick} of the beat of the node {node}")
            })?;
            for answer in answers {
                let answered_after_ms = answer.answered_after_us as f64 / 1e3;
                tick.answered_after_ms = tick.answered_after_ms.max(answered_after_ms);
                if !answer.ran() {
                    tick.not_run.push(format!("{node} {}", answer.outcome));
                } else if !made.nodes.contains(node) {
                    anyhow::bail!(
                        "the trace lacks the queue submission of tick {beat_tick} of the beat of \
                         the node {node}"
                    );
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

/// How many more submissions the device counted between the first answer in `window` and the last
/// than the log has lines of.
pub(super) fn submissions_in_no_line(
    records: &FrameProgramTickRecords,
    window: &MeasuredWindow,
) -> u64 {
    let Some([first, last]) = first_and_last_answered(&records.answered, window) else {
        return 0;
    };
    let counted = last
        .queue_submissions_of_the_device
        .saturating_sub(first.queue_submissions_of_the_device);
    let lines = records
        .submissions
        .iter()
        .filter(|submission| {
            submission.host_ns > first.host_ns && submission.host_ns <= last.host_ns
        })
        .count();
    counted.saturating_sub(lines as u64)
}

/// The longest a frame program tick blocked an engine thread on the GPU on each tick of the beat.
/// The engine logs a wait on the thread that answered the tick, once it has, so it is of the
/// node's latest answer before it.
fn blocked_on_the_gpu_on_each_tick(
    answered: &AnswersByNodeAndTick<'_>,
    waits: &[FrameProgramTickWaitRecord],
) -> BTreeMap<i64, f64> {
    let mut blocked: BTreeMap<i64, f64> = BTreeMap::new();
    for wait in waits {
        let waited_on = answered
            .get(wait.node_run_id.as_str())
            .into_iter()
            .flatten()
            .filter(|(_, answers)| answers.iter().any(|answer| answer.host_ns <= wait.host_ns))
            .map(|(beat_tick, _)| *beat_tick)
            .next_back();
        if let Some(beat_tick) = waited_on {
            let longest = blocked.entry(beat_tick).or_default();
            *longest = longest.max(wait.waited_ms);
        }
    }
    blocked
}
