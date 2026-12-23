// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The three claims judged over the measured ticks, and the line each is reported by.

use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use anyhow::{Context, Result};

use super::super::measurement::Spread;
use super::{
    ClaimsOnEachVersion, MOST_QUEUE_SUBMISSIONS_OF_A_TICK, QueueSubmissionsOfEachTick,
    TickOfTheBeat, TicksHeld, TicksOfTheBeatReading,
};

/// The most ticks named for a claim that does not hold; every one is in the table of ticks.
const TICKS_NAMED: usize = 5;

/// One claim of a reading, as it is reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimRead {
    pub holds: bool,
    /// The claim, as the command names it when it does not hold.
    pub claim: String,
    /// Whether it holds, its numbers and its worst tick.
    pub line: String,
}

impl ClaimRead {
    fn of(holds: bool, claim: &str, numbers: &str) -> Self {
        let verdict = if holds { "holds" } else { "DOES NOT HOLD" };
        Self {
            holds,
            claim: claim.to_owned(),
            line: format!("{claim}: {verdict}. {numbers}"),
        }
    }
}

impl TicksOfTheBeatReading {
    /// Each claim, whether it holds, and its numbers.
    pub fn claims(&self) -> [ClaimRead; 3] {
        let submissions = &self.queue_submissions;
        let by_count: Vec<String> = submissions
            .ticks_by_queue_submissions
            .iter()
            .map(|(count, ticks)| format!("{count} on {ticks}"))
            .collect();
        let submitted_nothing: Vec<String> = self
            .ticks
            .iter()
            .flat_map(|tick| {
                tick.submitted_nothing
                    .iter()
                    .map(|node| format!("{node} on tick {}", tick.beat_tick))
            })
            .collect();
        let most = &submissions.worst_tick;
        let held = &self.held;
        let slowest = &held.worst_tick;
        let claims = &self.claims_on_each_version;
        [
            ClaimRead::of(
                submissions.holds,
                &format!("at most {MOST_QUEUE_SUBMISSIONS_OF_A_TICK} queue submissions a tick"),
                &format!(
                    "Judged are those on the engine's own device that a node on the beat asked for \
                     or that name nobody, not those of the types named off the beat ({}). Of {} \
                     ticks, {}; the worst, tick {}, took {}: {} of its nodes, {} unnamed and {} \
                     missing from the log, each of these two counted against every tick it can \
                     belong to; beside them, off the beat: {}{}{}",
                    match submissions.node_types_off_the_beat.as_slice() {
                        [] => "none".to_owned(),
                        named => named.join(", "),
                    },
                    self.ticks.len(),
                    by_count.join(", "),
                    most.beat_tick,
                    most.queue_submissions(),
                    most.queue_submissions_on_the_beat,
                    most.queue_submissions_naming_nobody,
                    most.queue_submissions_missing_from_the_log,
                    by_node(&most.queue_submissions_off_the_beat),
                    named_after("; past it", &submissions.ticks_past_the_most),
                    named_after("; ran and submitted nothing", &submitted_nothing),
                ),
            ),
            ClaimRead::of(
                held.holds,
                "no tick held",
                &format!(
                    "Answered after {} ms; the worst, tick {}, after {:.2} ms with a longest \
                     wait on the GPU of {:.4} ms{}{}; the longest wait of all, {:.4} ms, on tick \
                     {}{}",
                    held.answered_after,
                    slowest.beat_tick,
                    slowest.answered_after_ms,
                    slowest.longest_wait_on_the_gpu_ms,
                    named_after(", not run", &slowest.not_run),
                    named_after(", read still written", &slowest.versions_still_written),
                    held.longest_wait_on_the_gpu_ms,
                    held.tick_of_the_longest_wait,
                    named_after("; held", &held.ticks_held),
                ),
            ),
            ClaimRead::of(
                claims.holds,
                "each of the slower node's frames claimed once",
                &format!(
                    "{} claim(s) on {} frame(s); the worst, {}, {} time(s), last on tick {}{}",
                    claims.claims,
                    claims.versions,
                    claims.worst_version,
                    claims.claims_on_the_worst_version,
                    claims.worst_tick,
                    named_after("; claimed again", &claims.versions_claimed_again),
                ),
            ),
        ]
    }
}

/// The submissions of each node, as `mask 1, source 1`, or `none`.
pub(super) fn by_node(submissions: &BTreeMap<String, u64>) -> String {
    if submissions.is_empty() {
        return "none".to_owned();
    }
    let of_each: Vec<String> = submissions
        .iter()
        .map(|(node, count)| format!("{node} {count}"))
        .collect();
    of_each.join(", ")
}

/// `label` and the first of `named`, with how many there are; nothing when there are none.
fn named_after(label: &str, named: &[impl ToString]) -> String {
    if named.is_empty() {
        return String::new();
    }
    let first: Vec<String> = named
        .iter()
        .take(TICKS_NAMED)
        .map(ToString::to_string)
        .collect();
    let more = if named.len() > TICKS_NAMED {
        ", …"
    } else {
        ""
    };
    format!("{label} ({}): {}{more}", named.len(), first.join(", "))
}

pub(super) fn queue_submissions_of_each_tick(
    ticks: &[TickOfTheBeat],
    node_types_off_the_beat: &[String],
) -> Result<QueueSubmissionsOfEachTick> {
    let mut ticks_by_queue_submissions: BTreeMap<u64, usize> = BTreeMap::new();
    for tick in ticks {
        *ticks_by_queue_submissions
            .entry(tick.queue_submissions())
            .or_default() += 1;
    }
    let ticks_past_the_most: Vec<i64> = ticks
        .iter()
        .filter(|tick| tick.queue_submissions() > MOST_QUEUE_SUBMISSIONS_OF_A_TICK)
        .map(|tick| tick.beat_tick)
        .collect();
    Ok(QueueSubmissionsOfEachTick {
        holds: ticks_past_the_most.is_empty(),
        worst_tick: ticks
            .iter()
            .max_by_key(|tick| tick.queue_submissions())
            .cloned()
            .context("no tick of the beat was measured")?,
        ticks_by_queue_submissions,
        ticks_past_the_most,
        node_types_off_the_beat: node_types_off_the_beat.to_vec(),
    })
}

pub(super) fn ticks_held(ticks: &[TickOfTheBeat], beat_interval_ms: f64) -> Result<TicksHeld> {
    let ticks_held: Vec<i64> = ticks
        .iter()
        .filter(|tick| tick.was_held(beat_interval_ms))
        .map(|tick| tick.beat_tick)
        .collect();
    let longest_wait = ticks
        .iter()
        .max_by(|one, other| {
            one.longest_wait_on_the_gpu_ms
                .total_cmp(&other.longest_wait_on_the_gpu_ms)
        })
        .context("no tick of the beat was measured")?;
    let answered_after: Vec<f64> = ticks.iter().map(|tick| tick.answered_after_ms).collect();
    Ok(TicksHeld {
        holds: ticks_held.is_empty(),
        worst_tick: ticks
            .iter()
            .max_by(|one, other| {
                one.was_held(beat_interval_ms)
                    .cmp(&other.was_held(beat_interval_ms))
                    .then(one.answered_after_ms.total_cmp(&other.answered_after_ms))
            })
            .cloned()
            .context("no tick of the beat was measured")?,
        answered_after: Spread::of_any(&answered_after)?
            .context("no tick of the beat was measured")?,
        longest_wait_on_the_gpu_ms: longest_wait.longest_wait_on_the_gpu_ms,
        tick_of_the_longest_wait: longest_wait.beat_tick,
        ticks_held,
    })
}

/// How often each version claimed on one of the `measured` ticks was claimed over the whole run,
/// from the ticks each was claimed on.
pub(super) fn claims_on_each_version(
    mut claimed_on: BTreeMap<&str, Vec<Option<i64>>>,
    measured: &RangeInclusive<i64>,
) -> Result<ClaimsOnEachVersion> {
    claimed_on.retain(|_, ticks| ticks.iter().flatten().any(|tick| measured.contains(tick)));
    let (worst_version, ticks_of_the_worst) = claimed_on
        .iter()
        .max_by_key(|(_, ticks)| ticks.len())
        .context("no frame of the slower node was claimed on a measured tick")?;
    let versions_claimed_again: Vec<String> = claimed_on
        .iter()
        .filter(|(_, ticks)| ticks.len() > 1)
        .map(|(surface_id, _)| (*surface_id).to_owned())
        .collect();
    Ok(ClaimsOnEachVersion {
        holds: versions_claimed_again.is_empty(),
        versions: claimed_on.len(),
        claims: claimed_on.values().map(Vec::len).sum(),
        worst_version: (*worst_version).to_owned(),
        claims_on_the_worst_version: ticks_of_the_worst.len(),
        worst_tick: ticks_of_the_worst
            .iter()
            .flatten()
            .max()
            .copied()
            .unwrap_or_default(),
        versions_claimed_again,
    })
}
