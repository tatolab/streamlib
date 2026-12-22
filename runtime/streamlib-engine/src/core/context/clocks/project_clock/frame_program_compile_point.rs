// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one place each tick of a project's GPU nodes on the beat is compiled.
//!
//! A member is a node the step coordinator placed on the beat, a root of it or
//! a follower, whose helper hands the engine ticks of a retained frame
//! program. Its ticks are collected by its depth on the beat: a collection
//! opens with the first tick handed in after the last compile at that depth,
//! and compiles once every member expected in it is in. A clock running free
//! of the step barrier also compiles a collection at its cutoff, so a member
//! that is late or gone holds no other member's tick past it, and a late tick
//! opens the next collection. Behind the barrier the ledger closes it: the
//! step coordinator compiles a collection once each expected member absent
//! from it has finished the step, and there is no cutoff.
//!
//! A compile hands each tick collected its turn to submit, in node order.
//! Each member then runs its own tick on its own worker's thread, all of
//! them at once, so each prepares its work while the others prepare theirs,
//! and the work of every tick that hands any in is submitted together, once
//! none is still preparing: handed over in node order, and submitted in the
//! order `order_of_the_lists` gives it. No thread is started for it, and
//! nothing here waits on a value a helper signals.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::frame_program_ticks_submitted_together::TurnsOfOneCompile;
pub(crate) use super::frame_program_ticks_submitted_together::{
    FrameProgramTickTurnToSubmit, TickOfTheBeatAtOneDepth, WhetherATickOfTheBeatRuns,
};
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex, MutexGuard};
use streamlib_ipc_types::FrameProgramTickAnswered;

/// Longest a tick waits behind the step barrier before it reads again how its
/// clock runs: a clock that comes to run free of the barrier compiles at a
/// cutoff from then on.
const READ_HOW_THE_CLOCK_RUNS_AGAIN_EVERY: Duration = Duration::from_millis(50);

/// How a collection compiles on the clock as it runs now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HowACollectionCompiles {
    /// Behind the step barrier: once every expected member is in, or the rest
    /// have finished the step.
    ByTheLedger,
    /// Free of the step barrier: once every expected member is in, or this
    /// long after the collection opened.
    ByItsCutoff(Duration),
}

/// Why a collection compiled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WhyACollectionCompiled {
    EveryExpectedMemberIsIn,
    AtItsCutoff,
    TheRestFinishedTheStep,
}

/// What the compile point has done since it began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameProgramCompilesCounted {
    pub(crate) compiles: u64,
    pub(crate) compiles_at_their_cutoff: u64,
    pub(crate) compiles_once_the_rest_finished_the_step: u64,
    pub(crate) ticks_compiled: u64,
    /// Ticks taken back from their collection by their member leaving.
    pub(crate) ticks_withdrawn: u64,
    /// Workers that left, each taking back its own ticks still collected.
    pub(crate) workers_left: u64,
}

/// What became of a tick handed to the compile point.
pub(crate) enum FrameProgramTickAtTheCompilePoint {
    /// Its compile handed it its turn, and its own thread ran it.
    Answered(Box<FrameProgramTickAnswered>),
    /// Its node is not a member, so it was not taken: the caller runs it.
    NotAMember,
    /// Its worker left before it was handed in or before its collection
    /// compiled, so it never ran.
    Withdrawn,
}

/// The number the compile point gave one worker handing a node's ticks in:
/// a worker started again for the node is numbered after it, so the ticks of
/// a worker that left are refused while its replacement's are taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FrameProgramWorkerNumber(u64);

#[cfg(test)]
impl FrameProgramWorkerNumber {
    /// The worker numbered `number`, for a test handing ticks in itself.
    pub(crate) const fn numbered(number: u64) -> Self {
        Self(number)
    }
}

/// A member's tick, by its node and program, kept until its collection
/// compiles.
struct FrameProgramTickCollected {
    ticket: u64,
    node_run_id: String,
    worker_number: FrameProgramWorkerNumber,
    program_id: u64,
    /// The node's frame the tick is of; 0 for one that names none.
    frame_number: u64,
}

/// The tick of the beat the latest collection compiled at one depth was of, and
/// the frame each member that had a tick in it, or in one before it of the same
/// tick, ran it as.
struct LatestTickOfTheBeatAtOneDepth {
    tick: Arc<TickOfTheBeatAtOneDepth>,
    frame_of_each_member: HashMap<String, u64>,
}

impl LatestTickOfTheBeatAtOneDepth {
    /// Whether `ticks`, collected after it, are of it too: each the first of a
    /// member late for it, or another program of a frame it already ran.
    fn goes_on_with(&self, ticks: &[FrameProgramTickCollected]) -> bool {
        ticks.iter().all(|tick| {
            self.frame_of_each_member
                .get(&tick.node_run_id)
                .is_none_or(|frame| *frame != 0 && *frame == tick.frame_number)
        })
    }
}

/// The ticks handed in at one depth since its last compile.
struct FrameProgramTicksCollectedAtOneDepth {
    opened_at: Instant,
    ticks: Vec<FrameProgramTickCollected>,
}

/// The turn a compile handed a tick, or that the tick was taken back, kept
/// until the tick's own thread reads it.
enum WhatBecameOfATick {
    ItsTurn(FrameProgramTickTurnToSubmit),
    Withdrawn,
}

#[derive(Default)]
struct WhatTheCompilePointHolds {
    /// Each node on the beat by its depth, as the step coordinator told it.
    depth_on_the_beat_of_each_node: BTreeMap<String, u32>,
    /// Each node that has handed a tick in since it last left, by the worker
    /// that handed in its latest.
    members_handing_ticks_in: BTreeMap<String, FrameProgramWorkerNumber>,
    /// The latest worker of each node to leave; it and every worker of the
    /// node numbered before it hand no tick in.
    latest_worker_gone_of_each_node: HashMap<String, FrameProgramWorkerNumber>,
    next_worker_number: u64,
    collecting_by_depth: BTreeMap<u32, FrameProgramTicksCollectedAtOneDepth>,
    /// How many collections have compiled at each depth; the one open is
    /// numbered so.
    collections_compiled_by_depth: BTreeMap<u32, u64>,
    latest_tick_of_the_beat_by_depth: BTreeMap<u32, LatestTickOfTheBeatAtOneDepth>,
    /// The depth and the number of the latest collection each member had a
    /// tick compiled in.
    latest_collection_of_each_member: HashMap<String, (u32, u64)>,
    what_became_of_each_ticket: HashMap<u64, WhatBecameOfATick>,
    next_ticket: u64,
    counted: FrameProgramCompilesCounted,
    #[cfg(test)]
    ticks_that_waited_for_the_rest_of_their_compile: Arc<AtomicU64>,
}

/// A member free of the barrier is expected in a collection when it had a tick
/// compiled in one of this many collections before it at its depth, so a
/// member that stops ticking holds at most that many cutoffs.
const COLLECTIONS_A_MEMBER_IS_EXPECTED_IN_AFTER_ITS_LATEST: u64 = 2;

impl WhatTheCompilePointHolds {
    fn members_at(&self, depth: u32) -> impl Iterator<Item = &str> {
        self.members_handing_ticks_in
            .keys()
            .map(String::as_str)
            .filter(move |node| self.depth_on_the_beat_of_each_node.get(*node) == Some(&depth))
    }

    fn has_left(&self, node_run_id: &str, worker_number: FrameProgramWorkerNumber) -> bool {
        self.latest_worker_gone_of_each_node
            .get(node_run_id)
            .is_some_and(|latest_gone| *latest_gone >= worker_number)
    }

    /// Whether the worker handing in the latest tick of the member
    /// `node_run_id` has left.
    fn the_latest_worker_of_the_member_has_left(&self, node_run_id: &str) -> bool {
        self.members_handing_ticks_in
            .get(node_run_id)
            .is_some_and(|worker_number| self.has_left(node_run_id, *worker_number))
    }

    fn holds_a_tick_of(
        collection: &FrameProgramTicksCollectedAtOneDepth,
        node_run_id: &str,
    ) -> bool {
        collection
            .ticks
            .iter()
            .any(|tick| tick.node_run_id == node_run_id)
    }

    /// Whether every member expected in the collection open at `depth` is in:
    /// behind the barrier every member at that depth, and free of it every
    /// member at that depth with a tick compiled there lately. A member is in
    /// with a tick of any of its programs: its worker hands in one tick at a
    /// time.
    fn every_expected_member_is_in(&self, depth: u32, how: HowACollectionCompiles) -> bool {
        let Some(collection) = self.collecting_by_depth.get(&depth) else {
            return false;
        };
        let open = self
            .collections_compiled_by_depth
            .get(&depth)
            .copied()
            .unwrap_or(0);
        self.members_at(depth)
            .filter(|node| match how {
                HowACollectionCompiles::ByTheLedger => true,
                HowACollectionCompiles::ByItsCutoff(_) => self
                    .latest_collection_of_each_member
                    .get(*node)
                    .is_some_and(|&(latest_depth, latest)| {
                        latest_depth == depth
                            && latest.saturating_add(
                                COLLECTIONS_A_MEMBER_IS_EXPECTED_IN_AFTER_ITS_LATEST,
                            ) >= open
                    }),
            })
            .all(|node| Self::holds_a_tick_of(collection, node))
    }

    /// Why the collection open at `depth`, behind the barrier, compiles now
    /// that `has_finished_the_step` reads each member absent from it, if
    /// every one of them has finished the step.
    fn why_the_ledger_compiles_the_collection(
        &self,
        depth: u32,
        collection: &FrameProgramTicksCollectedAtOneDepth,
        has_finished_the_step: &impl Fn(&str) -> bool,
    ) -> Option<WhyACollectionCompiled> {
        let mut an_expected_member_is_absent = false;
        for node in self.members_at(depth) {
            if Self::holds_a_tick_of(collection, node) {
                continue;
            }
            if !has_finished_the_step(node) {
                return None;
            }
            an_expected_member_is_absent = true;
        }
        Some(if an_expected_member_is_absent {
            WhyACollectionCompiled::TheRestFinishedTheStep
        } else {
            WhyACollectionCompiled::EveryExpectedMemberIsIn
        })
    }

    fn why_the_collection_compiles_now(
        &self,
        depth: u32,
        how: HowACollectionCompiles,
        now: Instant,
    ) -> Option<WhyACollectionCompiled> {
        let collection = self.collecting_by_depth.get(&depth)?;
        if self.every_expected_member_is_in(depth, how) {
            return Some(WhyACollectionCompiled::EveryExpectedMemberIsIn);
        }
        match how {
            HowACollectionCompiles::ByItsCutoff(cutoff) if now >= collection.opened_at + cutoff => {
                Some(WhyACollectionCompiled::AtItsCutoff)
            }
            _ => None,
        }
    }

    /// The depth and opening time of the collection holding `ticket`; none
    /// once a compile has taken it.
    fn the_collection_holding(&self, ticket: u64) -> Option<(u32, Instant)> {
        self.collecting_by_depth
            .iter()
            .find(|(_, collection)| collection.ticks.iter().any(|tick| tick.ticket == ticket))
            .map(|(depth, collection)| (*depth, collection.opened_at))
    }

    /// The tick of the beat `ticks`, collection `number` at `depth`, are of: the
    /// one the collection before was of, where they go on with it, or the next.
    fn the_tick_of_the_beat_of(
        &mut self,
        (depth, number): (u32, u64),
        ticks: &[FrameProgramTickCollected],
    ) -> Arc<TickOfTheBeatAtOneDepth> {
        if self
            .latest_tick_of_the_beat_by_depth
            .get(&depth)
            .is_some_and(|latest| !latest.goes_on_with(ticks))
        {
            self.latest_tick_of_the_beat_by_depth.remove(&depth);
        }
        let latest = self
            .latest_tick_of_the_beat_by_depth
            .entry(depth)
            .or_insert_with(|| LatestTickOfTheBeatAtOneDepth {
                tick: Arc::new(TickOfTheBeatAtOneDepth::numbered(depth, number)),
                frame_of_each_member: HashMap::new(),
            });
        latest.frame_of_each_member.extend(
            ticks
                .iter()
                .map(|tick| (tick.node_run_id.clone(), tick.frame_number)),
        );
        Arc::clone(&latest.tick)
    }

    /// Compile the collection open at `depth`: hand each tick in it its turn
    /// to submit, in node order, for its own thread to read, counting the
    /// collection compiled and noting each program in it as compiled in it.
    fn compile_the_collection(&mut self, depth: u32, why: WhyACollectionCompiled) {
        let Some(collection) = self.collecting_by_depth.remove(&depth) else {
            return;
        };
        let compiled = self.collections_compiled_by_depth.entry(depth).or_insert(0);
        let number = *compiled;
        *compiled += 1;
        let mut ticks = collection.ticks;
        ticks.sort_by(|one, other| {
            (&one.node_run_id, one.program_id).cmp(&(&other.node_run_id, other.program_id))
        });
        for tick in &ticks {
            self.latest_collection_of_each_member
                .insert(tick.node_run_id.clone(), (depth, number));
        }
        self.counted.compiles += 1;
        self.counted.ticks_compiled += ticks.len() as u64;
        match why {
            WhyACollectionCompiled::EveryExpectedMemberIsIn => {}
            WhyACollectionCompiled::AtItsCutoff => self.counted.compiles_at_their_cutoff += 1,
            WhyACollectionCompiled::TheRestFinishedTheStep => {
                self.counted.compiles_once_the_rest_finished_the_step += 1
            }
        }
        tracing::debug!(
            target: "streamlib::frame_program_compile",
            depth,
            collection = number,
            ?why,
            ticks = ticks.len(),
            members = ?ticks.iter().map(|tick| tick.node_run_id.as_str()).collect::<Vec<_>>(),
            counted = ?self.counted,
            "a collection of frame program ticks compiles"
        );
        let turns = TurnsOfOneCompile::of_ticks(
            ticks.len(),
            self.the_tick_of_the_beat_of((depth, number), &ticks),
            #[cfg(test)]
            Arc::clone(&self.ticks_that_waited_for_the_rest_of_their_compile),
        );
        for (place, tick) in ticks.iter().enumerate() {
            self.what_became_of_each_ticket.insert(
                tick.ticket,
                WhatBecameOfATick::ItsTurn(FrameProgramTickTurnToSubmit::in_its_compile(
                    Arc::clone(&turns),
                    place,
                )),
            );
        }
    }
}

/// The compile point of one project's clock.
#[derive(Default)]
pub(crate) struct FrameProgramCompilePoint {
    holds: Mutex<WhatTheCompilePointHolds>,
    /// Notified whenever a compile hands its ticks their turns, a member
    /// leaves, or a tick is collected.
    a_collection_changed: Condvar,
}

impl FrameProgramCompilePoint {
    /// Note the depth on the beat of each node the step coordinator placed on
    /// it, replacing what it was told before.
    pub(crate) fn tell_the_depths_on_the_beat(&self, depth_of_each_node: BTreeMap<String, u32>) {
        self.holds.lock().depth_on_the_beat_of_each_node = depth_of_each_node;
        self.a_collection_changed.notify_all();
    }

    /// The depth on the beat of each node it was told.
    #[cfg(test)]
    pub(crate) fn depths_on_the_beat(&self) -> BTreeMap<String, u32> {
        self.holds.lock().depth_on_the_beat_of_each_node.clone()
    }

    /// Number a new worker handing ticks in, after every worker numbered
    /// before it.
    pub(crate) fn number_a_new_worker(&self) -> FrameProgramWorkerNumber {
        let mut holds = self.holds.lock();
        let worker_number = FrameProgramWorkerNumber(holds.next_worker_number);
        holds.next_worker_number += 1;
        worker_number
    }

    /// What the compile point has done since it began.
    #[cfg(test)]
    pub(crate) fn counted(&self) -> FrameProgramCompilesCounted {
        self.holds.lock().counted
    }

    /// Whether a tick the worker `worker_number` of the node `node_run_id`
    /// handed in waits in a collection, neither compiled nor withdrawn yet.
    #[cfg(test)]
    pub(crate) fn a_tick_of_the_worker_waits_in_a_collection(
        &self,
        node_run_id: &str,
        worker_number: FrameProgramWorkerNumber,
    ) -> bool {
        self.holds
            .lock()
            .collecting_by_depth
            .values()
            .flat_map(|collection| &collection.ticks)
            .any(|tick| tick.node_run_id == node_run_id && tick.worker_number == worker_number)
    }

    /// How many ticks have handed their work in with another tick of their
    /// compile still preparing its own, and waited for the rest.
    #[cfg(test)]
    pub(crate) fn ticks_that_waited_for_the_rest_of_their_compile(&self) -> u64 {
        self.holds
            .lock()
            .ticks_that_waited_for_the_rest_of_their_compile
            .load(Ordering::Relaxed)
    }

    /// Hand in a tick of the program `program_id` of the node `node_run_id`,
    /// of its frame `frame_number`, or 0 where it names none,
    /// from its worker `worker_number`, compiling as `how_it_compiles_now`
    /// says each time it is read, and once its collection compiles run
    /// `the_tick` on this thread with the turn to submit its compile handed
    /// it, answering what it answers. A node the step coordinator has not
    /// placed on the beat is no member: `the_tick` is never run, and the
    /// caller runs the tick itself. A worker that has left hands no tick in:
    /// its tick is withdrawn at once. A tick that panics panics here, on its
    /// own node's thread, and lets go of its turn as it unwinds.
    pub(crate) fn run_in_its_compile(
        &self,
        node_run_id: &str,
        worker_number: FrameProgramWorkerNumber,
        (program_id, frame_number): (u64, u64),
        how_it_compiles_now: impl Fn() -> HowACollectionCompiles,
        the_tick: impl FnOnce(FrameProgramTickTurnToSubmit) -> FrameProgramTickAnswered,
    ) -> FrameProgramTickAtTheCompilePoint {
        // Read with the compile point's hold released, so no lock is taken
        // under it.
        let mut how = how_it_compiles_now();
        let mut holds = self.holds.lock();
        let Some(depth) = holds
            .depth_on_the_beat_of_each_node
            .get(node_run_id)
            .copied()
        else {
            return FrameProgramTickAtTheCompilePoint::NotAMember;
        };
        if holds.has_left(node_run_id, worker_number) {
            return FrameProgramTickAtTheCompilePoint::Withdrawn;
        }
        holds
            .members_handing_ticks_in
            .insert(node_run_id.to_owned(), worker_number);
        let ticket = holds.next_ticket;
        holds.next_ticket += 1;
        holds
            .collecting_by_depth
            .entry(depth)
            .or_insert_with(|| FrameProgramTicksCollectedAtOneDepth {
                opened_at: Instant::now(),
                ticks: Vec::new(),
            })
            .ticks
            .push(FrameProgramTickCollected {
                ticket,
                node_run_id: node_run_id.to_owned(),
                worker_number,
                program_id,
                frame_number,
            });
        self.a_collection_changed.notify_all();
        loop {
            if let Some(what_became_of_it) = holds.what_became_of_each_ticket.remove(&ticket) {
                drop(holds);
                return match what_became_of_it {
                    WhatBecameOfATick::ItsTurn(turn) => {
                        FrameProgramTickAtTheCompilePoint::Answered(Box::new(the_tick(turn)))
                    }
                    WhatBecameOfATick::Withdrawn => FrameProgramTickAtTheCompilePoint::Withdrawn,
                };
            }
            // A ticket in no collection has been compiled or withdrawn, under
            // this hold, so what became of it was read above.
            let (depth_now, opened_at) = holds
                .the_collection_holding(ticket)
                .expect("a tick not yet compiled or withdrawn is in its collection");
            if let Some(why) = holds.why_the_collection_compiles_now(depth_now, how, Instant::now())
            {
                holds.compile_the_collection(depth_now, why);
                self.a_collection_changed.notify_all();
                continue;
            }
            let wait_until = match how {
                HowACollectionCompiles::ByItsCutoff(cutoff) => opened_at + cutoff,
                HowACollectionCompiles::ByTheLedger => {
                    Instant::now() + READ_HOW_THE_CLOCK_RUNS_AGAIN_EVERY
                }
            };
            self.a_collection_changed.wait_until(&mut holds, wait_until);
            how = MutexGuard::unlocked(&mut holds, &how_it_compiles_now);
        }
    }

    /// Behind the step barrier, compile each collection whose members
    /// expected in it and absent from it have all finished the step, as
    /// `has_finished_the_step` reads each by its node run id; each tick in
    /// it runs on its own member's thread.
    pub(crate) fn compile_each_collection_the_rest_of_whose_members_finished_the_step(
        &self,
        has_finished_the_step: impl Fn(&str) -> bool,
    ) {
        let mut holds = self.holds.lock();
        let mut compiled_any = false;
        loop {
            let ready = holds
                .collecting_by_depth
                .iter()
                .find_map(|(depth, collection)| {
                    holds
                        .why_the_ledger_compiles_the_collection(
                            *depth,
                            collection,
                            &has_finished_the_step,
                        )
                        .map(|why| (*depth, why))
                });
            let Some((depth, why)) = ready else {
                break;
            };
            holds.compile_the_collection(depth, why);
            compiled_any = true;
        }
        drop(holds);
        if compiled_any {
            self.a_collection_changed.notify_all();
        }
    }

    /// The worker `worker_number` of the node `node_run_id` hands no more
    /// ticks in, from now on or once it reads this: the node is expected in no
    /// collection until a worker numbered after it hands a tick in, and each
    /// tick of the worker still collected is taken back unrun. A tick of it
    /// already compiled runs on its own thread and is answered as usual.
    pub(crate) fn a_member_leaves(
        &self,
        node_run_id: &str,
        worker_number: FrameProgramWorkerNumber,
    ) {
        let mut holds = self.holds.lock();
        holds
            .latest_worker_gone_of_each_node
            .entry(node_run_id.to_owned())
            .and_modify(|latest_gone| *latest_gone = (*latest_gone).max(worker_number))
            .or_insert(worker_number);
        if holds.the_latest_worker_of_the_member_has_left(node_run_id) {
            holds.members_handing_ticks_in.remove(node_run_id);
            holds.latest_collection_of_each_member.remove(node_run_id);
            for latest in holds.latest_tick_of_the_beat_by_depth.values_mut() {
                // Its frames are counted anew by the worker after this one, so
                // one numbered as a frame of this worker's is not that frame.
                if let Some(frame) = latest.frame_of_each_member.get_mut(node_run_id) {
                    *frame = 0;
                }
            }
        }
        holds.counted.workers_left += 1;
        let mut withdrawn = Vec::new();
        for collection in holds.collecting_by_depth.values_mut() {
            withdrawn.extend(
                collection
                    .ticks
                    .extract_if(.., |tick| {
                        tick.node_run_id == node_run_id && tick.worker_number == worker_number
                    })
                    .map(|tick| tick.ticket),
            );
        }
        holds
            .collecting_by_depth
            .retain(|_, collection| !collection.ticks.is_empty());
        holds.counted.ticks_withdrawn += withdrawn.len() as u64;
        for ticket in withdrawn {
            holds
                .what_became_of_each_ticket
                .insert(ticket, WhatBecameOfATick::Withdrawn);
        }
        drop(holds);
        self.a_collection_changed.notify_all();
    }
}

impl super::ProjectClock {
    /// Where its GPU nodes on the beat hand in their frame programs' ticks.
    pub(crate) fn frame_program_compile_point(&self) -> &FrameProgramCompilePoint {
        &self.frame_program_compile_point
    }

    /// How a collection of frame program ticks compiles on this clock now:
    /// behind the step barrier by the ledger, else at a cutoff half its
    /// beat's period after it opened.
    pub(crate) fn how_a_collection_of_frame_program_ticks_compiles(
        &self,
    ) -> HowACollectionCompiles {
        if self.runs_behind_the_step_barrier() {
            return HowACollectionCompiles::ByTheLedger;
        }
        // A beat's period is positive: a beat of no frames, or over no
        // seconds, is never made.
        let half_the_period_ns = (self.beat().period_ns_rounded() / 2).unsigned_abs();
        HowACollectionCompiles::ByItsCutoff(Duration::from_nanos(half_the_period_ns))
    }
}
