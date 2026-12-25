// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one place each tick of a project's GPU nodes on the beat is compiled.
//!
//! A member is a node the step coordinator placed on the beat, a root of it or
//! a follower, whose helper hands the engine ticks of a retained frame
//! program. Members with only members between them share one collection of each
//! tick of the beat; one downstream of a node off the GPU that another member
//! feeds is in a later one. How many there are follows from the graph alone.
//!
//! A tick joins its collection as it is handed in and prepares at once, on its
//! own worker's thread, so its helper may be answered, and the members it feeds
//! join too, before anything is submitted. The collection closes once it waits
//! for no member more, and what its ticks handed in is submitted together. It
//! waits for each member expected in it. Behind the step barrier that is every
//! one that has not finished the step. Free of it, that is every one that ran
//! both of the last two ticks of the beat any member there ran, and for no
//! longer than a cutoff, so a member that is late or gone holds nothing past
//! it. A tick whose helper is answered only once it is submitted waits for no
//! member deeper than itself: one it feeds can't run before.
//!
//! Each tick handed in names the tick of the beat its run is on, so members are
//! known to run the same one whatever order they come in. One handed in from a
//! run on none is submitted alone: it waits for no member, and none for it.
//!
//! What else needs a collection's work submitted closes it: a reader or writer
//! outside it of what it writes, the next tick of a member in it, a later tick
//! of the beat, a request of a member's helper for what its tick holds, and a
//! member that leaves. Behind the barrier, where there is no cutoff, a
//! collection that still waits after
//! [`LONGEST_A_COLLECTION_WAITS_BEHIND_THE_STEP_BARRIER`] is closed too, and
//! from then on none waits for the member it waited for, or for what that one
//! feeds, before that member's own tick is in.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::collections_of_a_tick_of_the_beat::{
    CollectionsOfATickOfTheBeat, NodesOnTheBeatAndTheirLinks,
};
pub(crate) use super::frame_program_ticks_submitted_together::{
    FrameProgramTickTurnToSubmit, TickOfTheBeatAtOneDepth, WhetherATickOfTheBeatRuns,
};
use super::frame_program_ticks_submitted_together::{
    PlaceOfATickInItsCompile, TurnInACompile, TurnsOfOneCompile,
};
use super::members_of_the_latest_ticks_of_the_beat::{
    LATEST_TICKS_TOLD_APART, MembersOfTheLatestTicksOfTheBeat,
};

/// The longest a collection waits behind the step barrier for a member that has
/// not finished the step, past the latest tick to join it: far longer than a
/// step takes, and well within a helper's wait for its tick's answer.
const LONGEST_A_COLLECTION_WAITS_BEHIND_THE_STEP_BARRIER: Duration = Duration::from_secs(2);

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
    /// Behind the step barrier a member expected in it neither came nor
    /// finished the step in all the time it is waited for.
    AMemberWasWaitedForTooLong,
    /// Something outside it waits for what it writes or holds.
    SomethingOutsideItWaits,
    AMemberHandsItsNextTickIn,
    ALaterTickOfTheBeatCame,
    AMemberLeft,
    TheGraphChanged,
    /// The clock went behind the step barrier, or free of it, where ticks of
    /// the beat are counted apart.
    TheClockRunsAnotherWay,
}

/// What the compile point has done since it began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FrameProgramCompilesCounted {
    pub(crate) compiles: u64,
    pub(crate) compiles_at_their_cutoff: u64,
    pub(crate) compiles_once_the_rest_finished_the_step: u64,
    pub(crate) compiles_having_waited_too_long_for_a_member: u64,
    pub(crate) ticks_compiled: u64,
    /// Ticks refused for being handed in once their worker had left.
    pub(crate) ticks_withdrawn: u64,
    /// Workers that left.
    pub(crate) workers_left: u64,
}

impl FrameProgramCompilesCounted {
    pub(super) fn count_a_compile_of(&mut self, ticks: usize, why: WhyACollectionCompiled) {
        self.compiles += 1;
        self.ticks_compiled += ticks as u64;
        match why {
            WhyACollectionCompiled::AtItsCutoff => self.compiles_at_their_cutoff += 1,
            WhyACollectionCompiled::TheRestFinishedTheStep => {
                self.compiles_once_the_rest_finished_the_step += 1;
            }
            WhyACollectionCompiled::AMemberWasWaitedForTooLong => {
                self.compiles_having_waited_too_long_for_a_member += 1;
            }
            WhyACollectionCompiled::EveryExpectedMemberIsIn
            | WhyACollectionCompiled::SomethingOutsideItWaits
            | WhyACollectionCompiled::AMemberHandsItsNextTickIn
            | WhyACollectionCompiled::ALaterTickOfTheBeatCame
            | WhyACollectionCompiled::AMemberLeft
            | WhyACollectionCompiled::TheGraphChanged
            | WhyACollectionCompiled::TheClockRunsAnotherWay => {}
        }
    }
}

/// What became of a tick handed to the compile point, `Answer` being what its
/// own thread answers once it ran it.
pub(crate) enum FrameProgramTickAtTheCompilePoint<Answer> {
    /// It joined its collection, and its own thread ran it.
    Answered(Box<Answer>),
    /// Its node is not a member, so it was not taken: the caller runs it.
    NotAMember,
    /// Its worker left before it was handed in, so it never ran.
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

/// A member's tick as it is handed in.
#[derive(Clone, Copy)]
struct FrameProgramTickHandedIn<'node> {
    node_run_id: &'node Arc<str>,
    worker_number: FrameProgramWorkerNumber,
    depth_on_the_beat: u32,
    program_id: u64,
    /// The node's frame the tick is of; 0 for one that names none.
    frame_number: u64,
    /// The tick of the beat its run is on; `None` for a run on none.
    beat_tick: Option<i64>,
}

/// A tick of the beat the members at one depth ran, and the frame each member
/// that did first ran it as.
struct TickOfTheBeatRunAtOneDepth {
    beat_tick: i64,
    tick: Arc<TickOfTheBeatAtOneDepth>,
    frame_of_each_member: HashMap<Arc<str>, u64>,
}

/// A collection ticks join.
struct FrameProgramTicksCollected {
    turns: Arc<TurnsOfOneCompile>,
    opened_at: Instant,
    latest_joined_at: Instant,
    worker_of_each_member_in: BTreeMap<Arc<str>, FrameProgramWorkerNumber>,
    /// The tick of the beat it waits for members to run. Where every tick in it
    /// is of one submitted already without its member, that is the next to come.
    waits_for_beat_tick: i64,
    beat_ticks_in: BTreeSet<i64>,
}

impl FrameProgramTicksCollected {
    fn holds_the_beat_tick_it_waits_for(&self) -> bool {
        self.beat_ticks_in.contains(&self.waits_for_beat_tick)
    }

    /// Whether a member in it is yet to run the tick of the beat it waits for.
    fn holds_an_earlier_beat_tick(&self) -> bool {
        self.beat_ticks_in
            .first()
            .is_some_and(|earliest| *earliest < self.waits_for_beat_tick)
    }
}

struct WhatTheCompilePointHolds {
    /// The nodes on the beat, as the step coordinator told them.
    nodes: NodesOnTheBeatAndTheirLinks,
    /// Each node that has handed a tick in since it last left, by the worker
    /// that handed in its latest.
    members_handing_ticks_in: BTreeMap<Arc<str>, FrameProgramWorkerNumber>,
    /// The latest worker of each node to leave; it and every worker of the
    /// node numbered before it hand no tick in.
    latest_worker_gone_of_each_node: HashMap<String, FrameProgramWorkerNumber>,
    next_worker_number: u64,
    /// Each member once waited for too long, until it leaves or the graph
    /// changes, with the nodes that can't run before it: itself and all it
    /// feeds.
    held_up_by_each_member_waited_for_too_long: BTreeMap<String, BTreeSet<String>>,
    collections_of_a_tick: CollectionsOfATickOfTheBeat,
    /// The latest collection at each place among a tick's; one closed takes no
    /// more ticks.
    latest_collection_by_place: BTreeMap<usize, FrameProgramTicksCollected>,
    members_of_the_latest_ticks_by_place: BTreeMap<usize, MembersOfTheLatestTicksOfTheBeat>,
    /// The latest ticks of the beat run at each depth, the latest to begin last.
    latest_ticks_of_the_beat_by_depth: BTreeMap<u32, VecDeque<TickOfTheBeatRunAtOneDepth>>,
    ticks_of_the_beat_numbered: u64,
    /// Whether the clock ran behind the step barrier as the latest tick came;
    /// `None` before the first.
    clock_ran_behind_the_barrier: Option<bool>,
    longest_a_collection_waits_behind_the_barrier: Duration,
    counted: Arc<Mutex<FrameProgramCompilesCounted>>,
    #[cfg(test)]
    ticks_that_waited_for_the_rest_of_their_compile: Arc<AtomicU64>,
}

impl Default for WhatTheCompilePointHolds {
    fn default() -> Self {
        Self {
            nodes: NodesOnTheBeatAndTheirLinks::default(),
            members_handing_ticks_in: BTreeMap::new(),
            latest_worker_gone_of_each_node: HashMap::new(),
            next_worker_number: 0,
            held_up_by_each_member_waited_for_too_long: BTreeMap::new(),
            collections_of_a_tick: CollectionsOfATickOfTheBeat::default(),
            latest_collection_by_place: BTreeMap::new(),
            members_of_the_latest_ticks_by_place: BTreeMap::new(),
            latest_ticks_of_the_beat_by_depth: BTreeMap::new(),
            ticks_of_the_beat_numbered: 0,
            clock_ran_behind_the_barrier: None,
            longest_a_collection_waits_behind_the_barrier:
                LONGEST_A_COLLECTION_WAITS_BEHIND_THE_STEP_BARRIER,
            counted: Arc::default(),
            #[cfg(test)]
            ticks_that_waited_for_the_rest_of_their_compile: Arc::default(),
        }
    }
}

impl WhatTheCompilePointHolds {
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

    /// Close the collection at `place` for `why`, where it is open.
    fn close_the_collection(&mut self, place: usize, why: WhyACollectionCompiled) {
        let Some(collection) = self
            .latest_collection_by_place
            .remove(&place)
            .filter(|collection| !collection.turns.is_closed())
        else {
            return;
        };
        // The member it was submitted without, or one in it still to run its
        // tick, runs that after the others: it goes with the next.
        if collection.holds_the_beat_tick_it_waits_for()
            && (why == WhyACollectionCompiled::AtItsCutoff
                || collection.holds_an_earlier_beat_tick())
            && let Some(latest_ticks) = self.members_of_the_latest_ticks_by_place.get_mut(&place)
        {
            latest_ticks.note_a_tick_submitted_short_of_a_member(collection.waits_for_beat_tick);
        }
        collection.turns.close(why);
    }

    fn close_every_collection(&mut self, why: WhyACollectionCompiled) {
        for collection in std::mem::take(&mut self.latest_collection_by_place).values() {
            collection.turns.close(why);
        }
    }

    /// Note how the clock runs as a tick comes. Its steps behind the barrier and
    /// its beat free of it are counted apart, so where it changed, the
    /// collections open are closed and every tick of the beat run is forgotten.
    fn note_how_the_clock_runs(&mut self, how: HowACollectionCompiles) {
        let behind_the_barrier = how == HowACollectionCompiles::ByTheLedger;
        let ran_before = self
            .clock_ran_behind_the_barrier
            .replace(behind_the_barrier);
        if ran_before.is_some_and(|ran_before| ran_before != behind_the_barrier) {
            self.close_every_collection(WhyACollectionCompiled::TheClockRunsAnotherWay);
            self.members_of_the_latest_ticks_by_place.clear();
            self.latest_ticks_of_the_beat_by_depth.clear();
        }
    }

    /// Work out again which members share a collection. Where that changed,
    /// those open are closed and what each member ran lately is forgotten, a
    /// place no longer meaning what it did.
    fn work_out_which_members_share_a_collection(&mut self) {
        let collections_of_a_tick =
            CollectionsOfATickOfTheBeat::of_the_nodes(&self.nodes, |node| {
                self.members_handing_ticks_in.contains_key(node)
            });
        if collections_of_a_tick != self.collections_of_a_tick {
            self.collections_of_a_tick = collections_of_a_tick;
            self.close_every_collection(WhyACollectionCompiled::TheGraphChanged);
            self.members_of_the_latest_ticks_by_place.clear();
        }
    }

    /// Have `tick` join the open collection of its member, or one it opens. A
    /// member's next tick never joins the collection its last one is in, nor a
    /// later tick of the beat that of an earlier one. A tick of no tick of the
    /// beat has a collection to itself, closed already.
    fn have_a_tick_join_its_collection(
        &mut self,
        tick: FrameProgramTickHandedIn<'_>,
    ) -> (Arc<TurnsOfOneCompile>, PlaceOfATickInItsCompile) {
        if tick.beat_tick.is_some()
            && self
                .members_handing_ticks_in
                .insert(Arc::clone(tick.node_run_id), tick.worker_number)
                .is_none()
        {
            self.work_out_which_members_share_a_collection();
        }
        let place = self
            .collections_of_a_tick
            .place_of_the_one_at(tick.depth_on_the_beat);
        if let Some(collection) = self.latest_collection_by_place.get(&place) {
            if collection
                .worker_of_each_member_in
                .contains_key(tick.node_run_id)
            {
                self.close_the_collection(place, WhyACollectionCompiled::AMemberHandsItsNextTickIn);
            } else if collection.holds_the_beat_tick_it_waits_for()
                && tick
                    .beat_tick
                    .is_some_and(|beat_tick| beat_tick > collection.waits_for_beat_tick)
            {
                self.close_the_collection(place, WhyACollectionCompiled::ALaterTickOfTheBeatCame);
            }
        }
        let in_its_compile = PlaceOfATickInItsCompile {
            depth_on_the_beat: tick.depth_on_the_beat,
            node_run_id: Arc::clone(tick.node_run_id),
            program_id: tick.program_id,
            beat_tick: tick.beat_tick,
        };
        let Some(beat_tick) = tick.beat_tick else {
            let turns = self.turns_of_a_compile_opened_by(in_its_compile.clone());
            turns.close(WhyACollectionCompiled::EveryExpectedMemberIsIn);
            return (turns, in_its_compile);
        };
        let latest_ticks = self
            .members_of_the_latest_ticks_by_place
            .entry(place)
            .or_default();
        // A member late for its tick waits for the next with the first program
        // it runs of it alone, so it waits once whatever it runs.
        let is_its_first_of_the_tick = latest_ticks.note_a_member_runs(tick.node_run_id, beat_tick);
        let waits_for_beat_tick = latest_ticks
            .tick_submitted_short_of_a_member_from(beat_tick)
            .filter(|_| is_its_first_of_the_tick)
            .map_or(beat_tick, |short| short.saturating_add(1));
        let now = Instant::now();
        let joined = self
            .latest_collection_by_place
            .get_mut(&place)
            .and_then(|collection| {
                let every_tick_before_let_go = !collection.turns.a_tick_is_to_be_submitted();
                if !collection.turns.a_tick_joins(in_its_compile.clone()) {
                    return None;
                }
                if every_tick_before_let_go {
                    collection.opened_at = now;
                }
                collection.latest_joined_at = now;
                collection
                    .worker_of_each_member_in
                    .insert(Arc::clone(tick.node_run_id), tick.worker_number);
                if !collection.holds_the_beat_tick_it_waits_for() {
                    collection.waits_for_beat_tick =
                        collection.waits_for_beat_tick.max(waits_for_beat_tick);
                }
                collection.beat_ticks_in.insert(beat_tick);
                Some(Arc::clone(&collection.turns))
            });
        let turns = joined.unwrap_or_else(|| {
            let turns = self.turns_of_a_compile_opened_by(in_its_compile.clone());
            self.latest_collection_by_place.insert(
                place,
                FrameProgramTicksCollected {
                    turns: Arc::clone(&turns),
                    opened_at: now,
                    latest_joined_at: now,
                    worker_of_each_member_in: BTreeMap::from([(
                        Arc::clone(tick.node_run_id),
                        tick.worker_number,
                    )]),
                    waits_for_beat_tick,
                    beat_ticks_in: BTreeSet::from([beat_tick]),
                },
            );
            turns
        });
        (turns, in_its_compile)
    }

    /// The turns of a compile open to ticks, the one at `place` in it.
    fn turns_of_a_compile_opened_by(
        &self,
        place: PlaceOfATickInItsCompile,
    ) -> Arc<TurnsOfOneCompile> {
        let turns = TurnsOfOneCompile::open_to_ticks(
            Arc::clone(&self.counted),
            #[cfg(test)]
            Arc::clone(&self.ticks_that_waited_for_the_rest_of_their_compile),
        );
        turns.a_tick_joins(place);
        turns
    }

    /// The tick of the beat `tick` is of, as the members at its depth run it;
    /// `None` for one its member's own budget answers: of no tick of the beat,
    /// or of one its member ran as another frame, as a node following the beat
    /// does with what its inputs brought since.
    fn the_tick_of_the_beat_of(
        &mut self,
        tick: FrameProgramTickHandedIn<'_>,
    ) -> Option<Arc<TickOfTheBeatAtOneDepth>> {
        let beat_tick = tick.beat_tick?;
        let depth = tick.depth_on_the_beat;
        let number_at_another_depth = self
            .latest_ticks_of_the_beat_by_depth
            .values()
            .flatten()
            .find(|run| run.beat_tick == beat_tick)
            .map(|run| run.tick.number);
        let latest = self
            .latest_ticks_of_the_beat_by_depth
            .entry(depth)
            .or_default();
        let which = match latest.iter().position(|run| run.beat_tick == beat_tick) {
            Some(which) => which,
            None => {
                if latest.len() == LATEST_TICKS_TOLD_APART {
                    latest.pop_front();
                }
                let number = number_at_another_depth.unwrap_or_else(|| {
                    let number = self.ticks_of_the_beat_numbered;
                    self.ticks_of_the_beat_numbered += 1;
                    number
                });
                latest.push_back(TickOfTheBeatRunAtOneDepth {
                    beat_tick,
                    tick: Arc::new(TickOfTheBeatAtOneDepth::numbered(depth, number)),
                    frame_of_each_member: HashMap::new(),
                });
                latest.len() - 1
            }
        };
        let run = &mut latest[which];
        let ran_as = *run
            .frame_of_each_member
            .entry(Arc::clone(tick.node_run_id))
            .or_insert(tick.frame_number);
        (ran_as == tick.frame_number).then(|| Arc::clone(&run.tick))
    }

    /// Each member `collection`, at `place`, waits for, by its depth, as it
    /// compiles `how` says: not in it and yet to run the tick of the beat it
    /// waits for, expected in that one, no deeper than a tick answered once
    /// submitted, and not held up by a member once waited for too long that is
    /// yet to run it too.
    fn members_waited_for(
        &self,
        place: usize,
        collection: &FrameProgramTicksCollected,
        how: HowACollectionCompiles,
    ) -> impl Iterator<Item = (u32, &str)> {
        let deepest_waited_for = collection
            .turns
            .shallowest_tick_answered_once_submitted()
            .unwrap_or(u32::MAX);
        let latest_ticks = self.members_of_the_latest_ticks_by_place.get(&place);
        let beat_tick = collection.waits_for_beat_tick;
        self.members_handing_ticks_in
            .keys()
            .filter_map(move |node| {
                let latest_ticks = latest_ticks?;
                let node: &str = node;
                let depth = *self.nodes.depth_of_each_node.get(node)?;
                let is_expected = match how {
                    HowACollectionCompiles::ByTheLedger => true,
                    HowACollectionCompiles::ByItsCutoff(_) => {
                        latest_ticks.ran_both_before(node, beat_tick)
                    }
                };
                (is_expected
                    && depth <= deepest_waited_for
                    && self.collections_of_a_tick.place_of_the_one_at(depth) == place
                    && !collection.worker_of_each_member_in.contains_key(node)
                    && !latest_ticks.has_run_it_or_a_later_one(node, beat_tick)
                    && !self.is_held_up_by_a_member_waited_for_too_long(node, beat_tick))
                .then_some((depth, node))
            })
    }

    /// Whether `node_run_id` is, or can't run before, a member once waited for
    /// too long that has yet to run the tick `beat_tick`.
    fn is_held_up_by_a_member_waited_for_too_long(
        &self,
        node_run_id: &str,
        beat_tick: i64,
    ) -> bool {
        self.held_up_by_each_member_waited_for_too_long
            .iter()
            .any(|(member, held_up)| {
                held_up.contains(node_run_id) && !self.a_member_has_run(member, beat_tick)
            })
    }

    /// Whether the member `node_run_id` ran the tick `beat_tick`, or one after
    /// it, at the place of its own collection.
    fn a_member_has_run(&self, node_run_id: &str, beat_tick: i64) -> bool {
        self.nodes
            .depth_of_each_node
            .get(node_run_id)
            .and_then(|depth| {
                let place = self.collections_of_a_tick.place_of_the_one_at(*depth);
                self.members_of_the_latest_ticks_by_place.get(&place)
            })
            .is_some_and(|latest_ticks| {
                latest_ticks.has_run_it_or_a_later_one(node_run_id, beat_tick)
            })
    }

    /// Why the collection at `place` is closed behind the step barrier, now
    /// that `has_finished_the_step` reads each member; `None` while it waits.
    /// A member waited for too long is waited for no more, until it leaves or
    /// the graph changes.
    fn why_the_ledger_closes_the_collection(
        &mut self,
        place: usize,
        has_finished_the_step: &impl Fn(&str) -> bool,
    ) -> Option<WhyACollectionCompiled> {
        let collection = self
            .latest_collection_by_place
            .get(&place)
            .filter(|collection| !collection.turns.is_closed())?;
        let waited_for: Vec<_> = self
            .members_waited_for(place, collection, HowACollectionCompiles::ByTheLedger)
            .collect();
        if waited_for.is_empty() {
            return Some(WhyACollectionCompiled::EveryExpectedMemberIsIn);
        }
        let unfinished: Vec<_> = waited_for
            .into_iter()
            .filter(|(_, node)| !has_finished_the_step(node))
            .collect();
        let Some(shallowest) = unfinished.iter().map(|(depth, _)| *depth).min() else {
            return Some(WhyACollectionCompiled::TheRestFinishedTheStep);
        };
        let waited = collection.latest_joined_at.elapsed();
        if waited < self.longest_a_collection_waits_behind_the_barrier
            || !collection.turns.a_tick_is_to_be_submitted()
        {
            return None;
        }
        let waited_for_too_long: Vec<String> = unfinished
            .into_iter()
            .filter(|(depth, _)| *depth == shallowest)
            .map(|(_, node)| node.to_owned())
            .collect();
        for node in waited_for_too_long {
            tracing::warn!(
                node = node.as_str(),
                ?waited,
                "a frame program's ticks waited too long for this node's in the same step, which \
                 may itself wait for what they draw: they are submitted without it, and no \
                 collection waits for this node's ticks from now on"
            );
            let held_up = self.nodes.the_node_and_all_it_feeds(&node);
            self.held_up_by_each_member_waited_for_too_long
                .insert(node, held_up);
        }
        Some(WhyACollectionCompiled::AMemberWasWaitedForTooLong)
    }
}

/// The compile point of one project's clock.
///
/// Lock order: its hold, then that of one compile's turns, then what was
/// counted, which is locked under either and with nothing under it.
#[derive(Default)]
pub(crate) struct FrameProgramCompilePoint {
    holds: Mutex<WhatTheCompilePointHolds>,
}

impl FrameProgramCompilePoint {
    /// Note where the nodes stand on the beat, as the step coordinator placed
    /// them, replacing what it was told before.
    pub(crate) fn tell_the_nodes_on_the_beat(&self, nodes: NodesOnTheBeatAndTheirLinks) {
        let mut holds = self.holds.lock();
        if holds.nodes == nodes {
            return;
        }
        let a_depth_changed = holds.nodes.depth_of_each_node != nodes.depth_of_each_node;
        holds.nodes = nodes;
        holds.held_up_by_each_member_waited_for_too_long.clear();
        if a_depth_changed {
            // A tick in one is ordered by the depth its member had.
            holds.close_every_collection(WhyACollectionCompiled::TheGraphChanged);
        }
        holds.work_out_which_members_share_a_collection();
    }

    /// The nodes on the beat it was told, and their links.
    #[cfg(test)]
    pub(crate) fn nodes_on_the_beat(&self) -> NodesOnTheBeatAndTheirLinks {
        self.holds.lock().nodes.clone()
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
        let counted = Arc::clone(&self.holds.lock().counted);
        let counted = counted.lock();
        *counted
    }

    /// Have a collection behind the step barrier wait at most `longest_wait`
    /// for a member.
    #[cfg(test)]
    pub(crate) fn wait_behind_the_barrier_at_most(&self, longest_wait: Duration) {
        self.holds
            .lock()
            .longest_a_collection_waits_behind_the_barrier = longest_wait;
    }

    /// Whether a tick the worker `worker_number` of the node `node_run_id`
    /// handed in is in a collection still open.
    #[cfg(test)]
    pub(crate) fn a_tick_of_the_worker_is_in_an_open_collection(
        &self,
        node_run_id: &str,
        worker_number: FrameProgramWorkerNumber,
    ) -> bool {
        self.holds
            .lock()
            .latest_collection_by_place
            .values()
            .any(|collection| {
                collection.worker_of_each_member_in.get(node_run_id) == Some(&worker_number)
                    && !collection.turns.is_closed()
            })
    }

    /// How many ticks have handed their work in and waited for more ticks to
    /// join their compile, or for one still preparing its own.
    #[cfg(test)]
    pub(crate) fn ticks_that_waited_for_the_rest_of_their_compile(&self) -> u64 {
        self.holds
            .lock()
            .ticks_that_waited_for_the_rest_of_their_compile
            .load(Ordering::Relaxed)
    }

    /// Have a tick of the program `program_id` of the node `node_run_id`, of
    /// its frame `frame_number`, or 0 where it names none, on the tick
    /// `beat_tick` of the beat, or on none, from its worker `worker_number`,
    /// join its collection, and run `the_tick` on this thread with its turn to
    /// submit with it, answering what it answers. While the tick waits for its
    /// submission, `how_it_compiles_now` and `its_next_tick_waits`, whether the
    /// worker is handed another meanwhile, are read again and again, with no
    /// lock held. A node the step coordinator
    /// has not placed on the beat is no member: `the_tick` is never run, and
    /// the caller runs the tick itself. A worker that has left hands no tick
    /// in: its tick is withdrawn at once. A tick that panics panics here, on
    /// its own node's thread, and lets go of its turn as it unwinds.
    pub(crate) fn run_in_its_compile<Answer>(
        &self,
        node_run_id: &str,
        worker_number: FrameProgramWorkerNumber,
        (program_id, frame_number, beat_tick): (u64, u64, Option<i64>),
        how_it_compiles_now: impl Fn() -> HowACollectionCompiles,
        its_next_tick_waits: impl Fn() -> bool,
        the_tick: impl FnOnce(FrameProgramTickTurnToSubmit<'_>) -> Answer,
    ) -> FrameProgramTickAtTheCompilePoint<Answer> {
        let how_it_compiles = how_it_compiles_now();
        let mut holds = self.holds.lock();
        let Some(&depth_on_the_beat) = holds.nodes.depth_of_each_node.get(node_run_id) else {
            return FrameProgramTickAtTheCompilePoint::NotAMember;
        };
        if holds.has_left(node_run_id, worker_number) {
            holds.counted.lock().ticks_withdrawn += 1;
            return FrameProgramTickAtTheCompilePoint::Withdrawn;
        }
        holds.note_how_the_clock_runs(how_it_compiles);
        let node_run_id: Arc<str> = Arc::from(node_run_id);
        let tick = FrameProgramTickHandedIn {
            node_run_id: &node_run_id,
            worker_number,
            depth_on_the_beat,
            program_id,
            frame_number,
            beat_tick,
        };
        let (turns, place) = holds.have_a_tick_join_its_collection(tick);
        let tick_of_the_beat = holds.the_tick_of_the_beat_of(tick);
        drop(holds);
        let turn = FrameProgramTickTurnToSubmit::in_a_compile(TurnInACompile {
            turns,
            place,
            tick_of_the_beat,
            close_it_where_it_waits_for_no_more: Box::new(|turns| {
                self.close_a_collection_that_waits_for_no_more(
                    turns,
                    how_it_compiles_now(),
                    its_next_tick_waits(),
                );
            }),
        });
        FrameProgramTickAtTheCompilePoint::Answered(Box::new(the_tick(turn)))
    }

    /// Close the collection of `turns`, compiling as `how` says, where it waits
    /// for no member more, its cutoff passed, or the next tick of a member in
    /// it waits.
    fn close_a_collection_that_waits_for_no_more(
        &self,
        turns: &Arc<TurnsOfOneCompile>,
        how: HowACollectionCompiles,
        a_next_tick_of_a_member_waits: bool,
    ) {
        let mut holds = self.holds.lock();
        let Some((&place, collection)) = holds
            .latest_collection_by_place
            .iter()
            .find(|(_, collection)| Arc::ptr_eq(&collection.turns, turns))
        else {
            return;
        };
        let why = if a_next_tick_of_a_member_waits {
            WhyACollectionCompiled::AMemberHandsItsNextTickIn
        } else if holds
            .members_waited_for(place, collection, how)
            .next()
            .is_none()
        {
            WhyACollectionCompiled::EveryExpectedMemberIsIn
        } else if matches!(
            how,
            HowACollectionCompiles::ByItsCutoff(cutoff) if collection.opened_at.elapsed() >= cutoff
        ) {
            WhyACollectionCompiled::AtItsCutoff
        } else {
            return;
        };
        holds.close_the_collection(place, why);
    }

    /// Behind the step barrier, close each collection whose members expected in
    /// it and absent from it have all finished the step, as
    /// `has_finished_the_step` reads each by its node run id, or are waited for
    /// too long; each tick in it runs on its own member's thread.
    pub(crate) fn compile_each_collection_the_rest_of_whose_members_finished_the_step(
        &self,
        has_finished_the_step: impl Fn(&str) -> bool,
    ) {
        let mut holds = self.holds.lock();
        let places: Vec<usize> = holds.latest_collection_by_place.keys().copied().collect();
        for place in places {
            if let Some(why) =
                holds.why_the_ledger_closes_the_collection(place, &has_finished_the_step)
            {
                holds.close_the_collection(place, why);
            }
        }
    }

    /// The worker `worker_number` of the node `node_run_id` hands no more
    /// ticks in, from now on or once it reads this: the node is expected in no
    /// collection until a worker numbered after it hands a tick in. A tick of
    /// it already handed in runs on its own thread, and its collection closes,
    /// so it waits for no other member.
    pub(crate) fn a_member_leaves(
        &self,
        node_run_id: &str,
        worker_number: FrameProgramWorkerNumber,
    ) {
        let mut holds = self.holds.lock();
        holds.counted.lock().workers_left += 1;
        holds
            .latest_worker_gone_of_each_node
            .entry(node_run_id.to_owned())
            .and_modify(|latest_gone| *latest_gone = (*latest_gone).max(worker_number))
            .or_insert(worker_number);
        let holding_a_tick_of_it: Vec<usize> = holds
            .latest_collection_by_place
            .iter()
            .filter(|(_, collection)| {
                collection.worker_of_each_member_in.get(node_run_id) == Some(&worker_number)
            })
            .map(|(place, _)| *place)
            .collect();
        for place in holding_a_tick_of_it {
            holds.close_the_collection(place, WhyACollectionCompiled::AMemberLeft);
        }
        if holds.the_latest_worker_of_the_member_has_left(node_run_id) {
            holds.members_handing_ticks_in.remove(node_run_id);
            holds
                .held_up_by_each_member_waited_for_too_long
                .remove(node_run_id);
            for latest_ticks in holds.members_of_the_latest_ticks_by_place.values_mut() {
                latest_ticks.forget(node_run_id);
            }
            // Its frames are counted anew by the worker after this one.
            for run in holds
                .latest_ticks_of_the_beat_by_depth
                .values_mut()
                .flatten()
            {
                run.frame_of_each_member.remove(node_run_id);
            }
            holds.work_out_which_members_share_a_collection();
        }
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
