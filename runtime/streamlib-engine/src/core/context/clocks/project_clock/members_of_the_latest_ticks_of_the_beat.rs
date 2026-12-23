// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which members ran each of the latest ticks of the beat, in one place among
//! a tick's collections: whom a collection there waits for on a clock running
//! free of the step barrier, and who ran its tick already.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// How many of the latest ticks of the beat are told apart: enough for a member
/// one tick behind the others to have the two before its own known.
pub(super) const LATEST_TICKS_TOLD_APART: usize = 4;

/// The members that ran each of the latest ticks of the beat, by its index.
#[derive(Default)]
pub(super) struct MembersOfTheLatestTicksOfTheBeat {
    members_by_tick: BTreeMap<i64, BTreeSet<Arc<str>>>,
    /// The latest tick submitted without a member it waited for, or that a
    /// member in its collection has yet to run.
    latest_submitted_short_of_a_member: Option<i64>,
}

impl MembersOfTheLatestTicksOfTheBeat {
    /// Note the member `node_run_id` running the tick `beat_tick`, and answer
    /// whether it is the first it runs of that tick. A member's ticks only
    /// rise, so a later one it is noted in was counted on a clock running
    /// another way.
    pub(super) fn note_a_member_runs(&mut self, node_run_id: &Arc<str>, beat_tick: i64) -> bool {
        self.members_by_tick.retain(|tick, members| {
            if *tick > beat_tick {
                members.remove(node_run_id);
            }
            !members.is_empty()
        });
        let is_its_first_of_the_tick = self
            .members_by_tick
            .entry(beat_tick)
            .or_default()
            .insert(Arc::clone(node_run_id));
        while self.members_by_tick.len() > LATEST_TICKS_TOLD_APART {
            self.members_by_tick.pop_first();
        }
        is_its_first_of_the_tick
    }

    /// Note that the tick `beat_tick` was submitted without a member it waited
    /// for, or that a member in its collection has yet to run it.
    pub(super) fn note_a_tick_submitted_short_of_a_member(&mut self, beat_tick: i64) {
        self.latest_submitted_short_of_a_member = Some(beat_tick);
    }

    /// The latest tick submitted short of a member, where `beat_tick` is that
    /// one or one before it.
    pub(super) fn tick_submitted_short_of_a_member_from(&self, beat_tick: i64) -> Option<i64> {
        self.latest_submitted_short_of_a_member
            .filter(|short| beat_tick <= *short && self.members_by_tick.contains_key(short))
    }

    /// Whether the member ran the tick `beat_tick` or one after it.
    pub(super) fn has_run_it_or_a_later_one(&self, node_run_id: &str, beat_tick: i64) -> bool {
        self.members_by_tick
            .range(beat_tick..)
            .any(|(_, members)| members.contains(node_run_id))
    }

    /// Whether the member ran both of the last two ticks before `beat_tick`
    /// that any member here ran.
    pub(super) fn ran_both_before(&self, node_run_id: &str, beat_tick: i64) -> bool {
        let mut latest_first = self.members_by_tick.range(..beat_tick).rev();
        (0..2).all(|_| {
            latest_first
                .next()
                .is_some_and(|(_, members)| members.contains(node_run_id))
        })
    }

    /// Forget every tick the member ran, once it left.
    pub(super) fn forget(&mut self, node_run_id: &str) {
        self.members_by_tick.retain(|_, members| {
            members.remove(node_run_id);
            !members.is_empty()
        });
    }
}
