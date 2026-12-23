// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each tick of the beat cost a project one node of which reads the frames of a slower one,
//! such as a compositor over a 15 Hz mask: the queue submissions that carried the tick's work,
//! whether the slower node held it, and how often each of the slower node's frames was claimed.
//!
//! The device counts every submission made on it, so a tick's count is all it made from the
//! reader's answer to the tick before until its answer to this one, less the slower node's own.
//! That node submits once for each frame it writes, at some time between the ticks that first
//! read the frame before and this one, so one submission is taken off one tick between those two:
//! the one with the most. Whatever else submits, a display or another program on the device, is
//! counted as the beat's, so it can fail the claim and never pass it. One case is not told apart:
//! a tick that made one submission too many, where another tick before the same frame made one
//! too few.
//!
//! A wait the GPU alone makes, one submission on another's semaphore, blocks no engine thread and
//! is in no record read here.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;

use anyhow::{Context, Result};
use serde::Serialize;

use super::measurement::Spread;
use super::records::MeasuredWindow;
use super::records::frame_program_ticks::{
    FrameProgramCollectionRecord, FrameProgramTickAnsweredRecord, FrameProgramTickWaitRecord,
};

/// The most queue submissions the work of one tick of the beat may take.
pub const MOST_QUEUE_SUBMISSIONS_OF_A_TICK: u64 = 2;

/// The most ticks named for a claim that does not hold; every one is in the table of ticks.
const TICKS_NAMED: usize = 5;

/// The engine's records a run is read from, each kind over the whole run.
pub struct FrameProgramTickRecords {
    pub answered: Vec<FrameProgramTickAnsweredRecord>,
    pub collections: Vec<FrameProgramCollectionRecord>,
    pub waits: Vec<FrameProgramTickWaitRecord>,
}

/// The one import whose frames come from a node slower than the beat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SlowerImport {
    /// The node reading the slower node's frames, by its run id.
    pub reader: String,
    pub program_id: u64,
    /// The import's place among the program's imports.
    pub import: u64,
}

/// One tick of the beat, as the window's table lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TickOfTheBeat {
    pub beat_tick: i64,
    /// The submissions counted as the beat's.
    pub queue_submissions: u64,
    /// The collections of frame program ticks that carried the tick's work.
    pub collections: u64,
    /// Every submission the device made over the tick.
    pub queue_submissions_of_the_device: u64,
    /// Those of them taken to be the slower node's.
    pub queue_submissions_of_the_slower_node: u64,
    /// The longest any node's frame program tick took to be answered.
    pub answered_after_ms: f64,
    /// The longest a frame program tick blocked an engine thread on the GPU.
    pub blocked_on_the_gpu_ms: f64,
    /// The slower node's frames the reader claimed on the tick.
    pub versions_claimed: Vec<String>,
}

impl TickOfTheBeat {
    /// Whether the tick is the first to read a frame of the slower node.
    fn claims_a_version(&self) -> bool {
        !self.versions_claimed.is_empty()
    }
}

/// Whether each tick of the beat took at most [`MOST_QUEUE_SUBMISSIONS_OF_A_TICK`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QueueSubmissionsOfEachTick {
    pub holds: bool,
    pub worst_tick: TickOfTheBeat,
    /// How many ticks took each number of submissions.
    pub ticks_by_queue_submissions: BTreeMap<u64, usize>,
    pub ticks_past_the_most: Vec<i64>,
}

/// Whether the slower node held a tick of the beat. Only a tick that first reads one of its
/// frames could wait for it: held is one of those that blocked an engine thread on the GPU, or
/// was answered later than the beat's interval, whatever the cause.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TicksHeldByTheSlowerNode {
    pub holds: bool,
    /// The slowest answered of the ticks that first read a frame of the slower node.
    pub worst_tick: TickOfTheBeat,
    pub answered_after_first_reading_a_version: Spread,
    /// The same of the ticks that read a frame read before; none when every tick read a new one.
    pub answered_after_reading_a_version_again: Option<Spread>,
    pub ticks_held: Vec<i64>,
}

/// Whether each of the slower node's frames was claimed once, however many ticks read it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ClaimsOnEachVersion {
    pub holds: bool,
    pub versions: usize,
    pub claims: usize,
    /// The version claimed most often, and how often.
    pub worst_version: String,
    pub claims_on_the_worst_version: usize,
    /// The tick of the beat the worst version was last claimed on.
    pub worst_tick: i64,
    pub versions_claimed_again: Vec<String>,
}

/// What each tick of the beat cost over the measured window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TicksOfTheBeatReading {
    pub first_tick: i64,
    pub last_tick: i64,
    pub slower_import: SlowerImport,
    pub queue_submissions: QueueSubmissionsOfEachTick,
    pub held_by_the_slower_node: TicksHeldByTheSlowerNode,
    pub claims_on_each_version: ClaimsOnEachVersion,
    #[serde(skip)]
    pub ticks: Vec<TickOfTheBeat>,
}

impl TicksOfTheBeatReading {
    /// The reading of `records` over `window`, on a beat of one tick each `beat_interval_ms`;
    /// refused by name for a tick, or a tick's collection, the records lack.
    pub fn of(
        records: &FrameProgramTickRecords,
        window: &MeasuredWindow,
        beat_interval_ms: f64,
    ) -> Result<Self> {
        let answered = AnswersByNodeAndTick::of(&records.answered);
        let slower_import = the_slower_import(&records.answered, window)?;
        let measured = answered.ticks_measured(&slower_import.reader, window)?;
        answered.refuse_a_tick_missing_from(&measured)?;
        let collections = collections_of_each_tick(&answered, &records.collections, &measured)?;
        let claims = claims_through(&slower_import, &records.answered)?;
        let ticks = each_tick(
            &answered,
            &records.waits,
            &slower_import,
            &collections,
            &claims,
            &measured,
        )?;
        Ok(Self {
            first_tick: *measured.start(),
            last_tick: *measured.end(),
            slower_import,
            queue_submissions: queue_submissions_of_each_tick(&ticks)?,
            held_by_the_slower_node: ticks_held_by_the_slower_node(&ticks, beat_interval_ms)?,
            claims_on_each_version: claims_on_each_version(&claims, &measured)?,
            ticks,
        })
    }

    /// Each claim that does not hold, as the command names it when it fails.
    pub fn claims_that_do_not_hold(&self) -> Vec<&'static str> {
        [
            (
                self.queue_submissions.holds,
                "the queue submissions of each tick",
            ),
            (
                self.held_by_the_slower_node.holds,
                "no tick held by the slower node",
            ),
            (
                self.claims_on_each_version.holds,
                "each version claimed once",
            ),
        ]
        .into_iter()
        .filter_map(|(holds, claim)| (!holds).then_some(claim))
        .collect()
    }

    /// A line for each claim: whether it holds, its numbers and its worst tick.
    pub fn report_lines(&self) -> Vec<String> {
        let verdict = |holds: bool| if holds { "holds" } else { "DOES NOT HOLD" };
        let submissions = &self.queue_submissions;
        let held = &self.held_by_the_slower_node;
        let claims = &self.claims_on_each_version;
        let by_count: Vec<String> = submissions
            .ticks_by_queue_submissions
            .iter()
            .map(|(count, ticks)| format!("{count} on {ticks}"))
            .collect();
        vec![
            format!(
                "at most {MOST_QUEUE_SUBMISSIONS_OF_A_TICK} queue submissions a tick: {}. Of {} \
                 ticks, {}; the worst, tick {}, took {} ({} by the whole device, {} of them the \
                 slower node's, and {} collection(s)){}",
                verdict(submissions.holds),
                self.ticks.len(),
                by_count.join(", "),
                submissions.worst_tick.beat_tick,
                submissions.worst_tick.queue_submissions,
                submissions.worst_tick.queue_submissions_of_the_device,
                submissions.worst_tick.queue_submissions_of_the_slower_node,
                submissions.worst_tick.collections,
                named_after("; past it", &submissions.ticks_past_the_most),
            ),
            format!(
                "no tick held by the slower node: {}. Answered after {} ms where a tick first read \
                 one of its frames{}; the worst, tick {}, after {:.2} ms, {:.2} ms of it blocked \
                 on the GPU{}",
                verdict(held.holds),
                held.answered_after_first_reading_a_version,
                held.answered_after_reading_a_version_again
                    .map_or_else(String::new, |spread| format!(", {spread} ms elsewhere")),
                held.worst_tick.beat_tick,
                held.worst_tick.answered_after_ms,
                held.worst_tick.blocked_on_the_gpu_ms,
                named_after("; held", &held.ticks_held),
            ),
            format!(
                "each of the slower node's frames claimed once: {}. {} claim(s) on {} frame(s); \
                 the worst, {}, {} time(s), last on tick {}{}",
                verdict(claims.holds),
                claims.claims,
                claims.versions,
                claims.worst_version,
                claims.claims_on_the_worst_version,
                claims.worst_tick,
                named_after("; claimed again", &claims.versions_claimed_again),
            ),
        ]
    }

    /// Every measured tick as a tab-separated table.
    pub fn table(&self) -> String {
        let mut table = "beat_tick\tqueue_submissions\tcollections\tdevice\tslower_node\t\
                         answered_after_ms\tblocked_on_the_gpu_ms\tversions_claimed\n"
            .to_owned();
        for tick in &self.ticks {
            table.push_str(&format!(
                "{}\t{}\t{}\t{}\t{}\t{:.3}\t{:.3}\t{}\n",
                tick.beat_tick,
                tick.queue_submissions,
                tick.collections,
                tick.queue_submissions_of_the_device,
                tick.queue_submissions_of_the_slower_node,
                tick.answered_after_ms,
                tick.blocked_on_the_gpu_ms,
                tick.versions_claimed.join(","),
            ));
        }
        table
    }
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

/// Every answer of the run, by the node and the tick of the beat it was on.
struct AnswersByNodeAndTick<'records> {
    by_node: BTreeMap<&'records str, BTreeMap<i64, Vec<&'records FrameProgramTickAnsweredRecord>>>,
}

impl<'records> AnswersByNodeAndTick<'records> {
    fn of(answered: &'records [FrameProgramTickAnsweredRecord]) -> Self {
        let mut by_node: BTreeMap<&str, BTreeMap<i64, Vec<&FrameProgramTickAnsweredRecord>>> =
            BTreeMap::new();
        for record in answered {
            if let Some(beat_tick) = record.beat_tick {
                by_node
                    .entry(&record.node_run_id)
                    .or_default()
                    .entry(beat_tick)
                    .or_default()
                    .push(record);
            }
        }
        Self { by_node }
    }

    /// The ticks of the beat from the first `reader` answered in `window` to the last.
    fn ticks_measured(&self, reader: &str, window: &MeasuredWindow) -> Result<RangeInclusive<i64>> {
        let in_the_window = |answers: &[&FrameProgramTickAnsweredRecord]| {
            answers.iter().any(|answer| window.holds(answer.host_ns))
        };
        let mut ticks = self
            .by_node
            .get(reader)
            .into_iter()
            .flatten()
            .filter(|(_, answers)| in_the_window(answers))
            .map(|(beat_tick, _)| *beat_tick);
        let first = ticks.next().with_context(|| {
            format!("{reader} answered no tick of the beat in the measured window")
        })?;
        Ok(first..=ticks.last().unwrap_or(first))
    }

    /// The nodes with a tick among `measured`.
    fn nodes_on(&self, measured: &RangeInclusive<i64>) -> Vec<&'records str> {
        self.by_node
            .iter()
            .filter(|(_, ticks)| ticks.range(measured.clone()).next().is_some())
            .map(|(node, _)| *node)
            .collect()
    }

    /// Refused when a node with a tick among `measured` lacks another of them.
    fn refuse_a_tick_missing_from(&self, measured: &RangeInclusive<i64>) -> Result<()> {
        for node in self.nodes_on(measured) {
            for beat_tick in measured.clone() {
                self.of_the_tick(node, beat_tick)?;
            }
        }
        Ok(())
    }

    /// The answers to `node` on `beat_tick`; refused when there is none.
    fn of_the_tick(
        &self,
        node: &str,
        beat_tick: i64,
    ) -> Result<&[&'records FrameProgramTickAnsweredRecord]> {
        self.by_node
            .get(node)
            .and_then(|ticks| ticks.get(&beat_tick))
            .map(Vec::as_slice)
            .with_context(|| {
                format!("the trace lacks tick {beat_tick} of the beat of the node {node}")
            })
    }

    /// Every submission the device had made by `node`'s last answer on `beat_tick`.
    fn queue_submissions_by(&self, node: &str, beat_tick: i64) -> Result<u64> {
        self.of_the_tick(node, beat_tick)?
            .iter()
            .map(|answer| answer.queue_submissions_of_the_device)
            .max()
            .context("a tick answered holds an answer")
    }
}

/// The one import on the beat that named at least two versions in `window`, and no more than one
/// for every two ticks of its node there: a slower node's. Refused when no import, or more than
/// one, did.
fn the_slower_import(
    answered: &[FrameProgramTickAnsweredRecord],
    window: &MeasuredWindow,
) -> Result<SlowerImport> {
    let mut ticks_of_each_node: BTreeMap<&str, BTreeSet<i64>> = BTreeMap::new();
    let mut versions_of_each_import: BTreeMap<(&str, u64, u64), BTreeSet<&str>> = BTreeMap::new();
    for record in window.select(answered) {
        let Some(beat_tick) = record.beat_tick else {
            continue;
        };
        ticks_of_each_node
            .entry(&record.node_run_id)
            .or_default()
            .insert(beat_tick);
        for claimed in &record.imported_versions_claimed {
            versions_of_each_import
                .entry((&record.node_run_id, record.program_id, claimed.import))
                .or_default()
                .insert(&claimed.surface_id);
        }
    }
    anyhow::ensure!(
        !ticks_of_each_node.is_empty(),
        "the trace holds no \"a frame program's tick is answered\" on a tick of the beat in the \
         measured window: this runtime writes none, or no node on the beat runs a frame program"
    );
    let slower: Vec<SlowerImport> = versions_of_each_import
        .into_iter()
        .filter(|((node, _, _), versions)| {
            let ticks = ticks_of_each_node.get(node).map_or(0, BTreeSet::len);
            versions.len() >= 2 && versions.len() * 2 <= ticks
        })
        .map(|((node, program_id, import), _)| SlowerImport {
            reader: node.to_owned(),
            program_id,
            import,
        })
        .collect();
    match slower.as_slice() {
        [only] => Ok(only.clone()),
        [] => anyhow::bail!(
            "no node on the beat claimed a slower node's frames in the measured window, so there \
             is no slower node to read the ticks against"
        ),
        several => anyhow::bail!(
            "{} imports on the beat read a slower node's frames, and the ticks are read against \
             one: {several:?}",
            several.len()
        ),
    }
}

/// How many of `collections` carried each of the `measured` ticks; refused when a tick answered
/// is in none.
fn collections_of_each_tick(
    answered: &AnswersByNodeAndTick<'_>,
    collections: &[FrameProgramCollectionRecord],
    measured: &RangeInclusive<i64>,
) -> Result<BTreeMap<i64, u64>> {
    let mut of_each_tick: BTreeMap<i64, u64> = BTreeMap::new();
    let mut members_of_each_tick: BTreeSet<(i64, &str)> = BTreeSet::new();
    for collection in collections {
        for beat_tick in &collection.beat_ticks {
            *of_each_tick.entry(*beat_tick).or_default() += 1;
            for member in &collection.members {
                members_of_each_tick.insert((*beat_tick, member));
            }
        }
    }
    for node in answered.nodes_on(measured) {
        for beat_tick in measured.clone() {
            anyhow::ensure!(
                members_of_each_tick.contains(&(beat_tick, node)),
                "the trace lacks the collection tick {beat_tick} of the beat of the node {node} \
                 was submitted in"
            );
        }
    }
    Ok(of_each_tick)
}

/// One claim on a version of the slower node's frames.
struct ClaimOnAVersion<'records> {
    beat_tick: i64,
    surface_id: &'records str,
}

/// Every claim made through `slower_import` over the run, in the order of their ticks; refused
/// when one was made on no tick of the beat.
fn claims_through<'records>(
    slower_import: &SlowerImport,
    answered: &'records [FrameProgramTickAnsweredRecord],
) -> Result<Vec<ClaimOnAVersion<'records>>> {
    let mut claims = Vec::new();
    for record in answered.iter().filter(|record| {
        record.node_run_id == slower_import.reader && record.program_id == slower_import.program_id
    }) {
        for claimed in &record.imported_versions_claimed {
            if claimed.import != slower_import.import {
                continue;
            }
            claims.push(ClaimOnAVersion {
                beat_tick: record.beat_tick.with_context(|| {
                    format!(
                        "{} claimed {} on no tick of the beat",
                        record.node_run_id, claimed.surface_id
                    )
                })?,
                surface_id: &claimed.surface_id,
            });
        }
    }
    claims.sort_by_key(|claim| claim.beat_tick);
    Ok(claims)
}

/// The tick each version was first claimed on, in the order of the ticks.
fn ticks_a_version_is_first_claimed_on(claims: &[ClaimOnAVersion<'_>]) -> Vec<i64> {
    let mut seen = BTreeSet::new();
    claims
        .iter()
        .filter(|claim| seen.insert(claim.surface_id))
        .map(|claim| claim.beat_tick)
        .collect()
}

/// Each of the `measured` ticks, the slower node's submissions taken off.
fn each_tick(
    answered: &AnswersByNodeAndTick<'_>,
    waits: &[FrameProgramTickWaitRecord],
    slower_import: &SlowerImport,
    collections: &BTreeMap<i64, u64>,
    claims: &[ClaimOnAVersion<'_>],
    measured: &RangeInclusive<i64>,
) -> Result<Vec<TickOfTheBeat>> {
    let blocked = blocked_on_the_gpu_on_each_tick(answered, waits);
    let nodes = answered.nodes_on(measured);
    let reader = &slower_import.reader;
    let mut ticks = Vec::new();
    for beat_tick in measured.clone() {
        let device = answered
            .queue_submissions_by(reader, beat_tick)?
            .checked_sub(answered.queue_submissions_by(reader, beat_tick - 1)?)
            .with_context(|| {
                format!("the device's count of queue submissions falls on tick {beat_tick}")
            })?;
        let mut answered_after_us = 0;
        for node in &nodes {
            for answer in answered.of_the_tick(node, beat_tick)? {
                answered_after_us = answered_after_us.max(answer.answered_after_us);
            }
        }
        ticks.push(TickOfTheBeat {
            beat_tick,
            queue_submissions: 0,
            collections: collections.get(&beat_tick).copied().unwrap_or_default(),
            queue_submissions_of_the_device: device,
            queue_submissions_of_the_slower_node: 0,
            answered_after_ms: answered_after_us as f64 / 1e3,
            blocked_on_the_gpu_ms: blocked.get(&beat_tick).copied().unwrap_or_default(),
            versions_claimed: claims
                .iter()
                .filter(|claim| claim.beat_tick == beat_tick)
                .map(|claim| claim.surface_id.to_owned())
                .collect(),
        });
    }
    for between in ticks_a_version_is_first_claimed_on(claims).windows(2) {
        let [version_before, this_version] = between else {
            continue;
        };
        if let Some(most) = ticks
            .iter_mut()
            .filter(|tick| tick.beat_tick > *version_before && tick.beat_tick <= *this_version)
            .max_by_key(|tick| tick.queue_submissions_of_the_device)
            .filter(|tick| tick.queue_submissions_of_the_device > 0)
        {
            most.queue_submissions_of_the_slower_node = 1;
        }
    }
    for tick in &mut ticks {
        tick.queue_submissions = tick
            .collections
            .max(tick.queue_submissions_of_the_device - tick.queue_submissions_of_the_slower_node);
    }
    Ok(ticks)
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
            .by_node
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

fn queue_submissions_of_each_tick(ticks: &[TickOfTheBeat]) -> Result<QueueSubmissionsOfEachTick> {
    let mut ticks_by_queue_submissions: BTreeMap<u64, usize> = BTreeMap::new();
    for tick in ticks {
        *ticks_by_queue_submissions
            .entry(tick.queue_submissions)
            .or_default() += 1;
    }
    let ticks_past_the_most: Vec<i64> = ticks
        .iter()
        .filter(|tick| tick.queue_submissions > MOST_QUEUE_SUBMISSIONS_OF_A_TICK)
        .map(|tick| tick.beat_tick)
        .collect();
    Ok(QueueSubmissionsOfEachTick {
        holds: ticks_past_the_most.is_empty(),
        worst_tick: ticks
            .iter()
            .max_by_key(|tick| tick.queue_submissions)
            .cloned()
            .context("no tick of the beat was measured")?,
        ticks_by_queue_submissions,
        ticks_past_the_most,
    })
}

fn ticks_held_by_the_slower_node(
    ticks: &[TickOfTheBeat],
    beat_interval_ms: f64,
) -> Result<TicksHeldByTheSlowerNode> {
    let (first_reading, reading_again): (Vec<&TickOfTheBeat>, Vec<&TickOfTheBeat>) =
        ticks.iter().partition(|tick| tick.claims_a_version());
    let answered_after = |ticks: &[&TickOfTheBeat]| -> Vec<f64> {
        ticks.iter().map(|tick| tick.answered_after_ms).collect()
    };
    let ticks_held: Vec<i64> = first_reading
        .iter()
        .filter(|tick| {
            tick.blocked_on_the_gpu_ms > 0.0 || tick.answered_after_ms > beat_interval_ms
        })
        .map(|tick| tick.beat_tick)
        .collect();
    Ok(TicksHeldByTheSlowerNode {
        holds: ticks_held.is_empty(),
        worst_tick: first_reading
            .iter()
            .max_by(|one, other| {
                (one.blocked_on_the_gpu_ms + one.answered_after_ms)
                    .total_cmp(&(other.blocked_on_the_gpu_ms + other.answered_after_ms))
            })
            .map(|tick| (*tick).clone())
            .context("no measured tick first read a frame of the slower node")?,
        answered_after_first_reading_a_version: Spread::of_any(&answered_after(&first_reading))?
            .context("no measured tick first read a frame of the slower node")?,
        answered_after_reading_a_version_again: Spread::of_any(&answered_after(&reading_again))?,
        ticks_held,
    })
}

/// How often each version claimed on one of the `measured` ticks was claimed over the whole run.
fn claims_on_each_version(
    claims: &[ClaimOnAVersion<'_>],
    measured: &RangeInclusive<i64>,
) -> Result<ClaimsOnEachVersion> {
    let mut ticks_of_each_version: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
    for claim in claims {
        ticks_of_each_version
            .entry(claim.surface_id)
            .or_default()
            .push(claim.beat_tick);
    }
    ticks_of_each_version
        .retain(|_, claimed_on| claimed_on.iter().any(|tick| measured.contains(tick)));
    let (worst_version, claimed_on) = ticks_of_each_version
        .iter()
        .max_by_key(|(_, claimed_on)| claimed_on.len())
        .context("no version of the slower node's frames was claimed on a measured tick")?;
    let versions_claimed_again: Vec<String> = ticks_of_each_version
        .iter()
        .filter(|(_, claimed_on)| claimed_on.len() > 1)
        .map(|(surface_id, _)| (*surface_id).to_owned())
        .collect();
    Ok(ClaimsOnEachVersion {
        holds: versions_claimed_again.is_empty(),
        versions: ticks_of_each_version.len(),
        claims: ticks_of_each_version.values().map(Vec::len).sum(),
        worst_version: (*worst_version).to_owned(),
        claims_on_the_worst_version: claimed_on.len(),
        worst_tick: claimed_on.last().copied().unwrap_or_default(),
        versions_claimed_again,
    })
}

#[cfg(test)]
mod tests;
