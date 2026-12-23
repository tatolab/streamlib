// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which members ran the tick of the beat under way and the two before it, in
//! one place among a tick's collections: whom a collection there waits for on
//! a clock running free of the step barrier.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Whether a member running its frame `frame_number` begins another tick of the
/// beat than the one it ran as `ran_as`, `None` where it has yet to run that
/// one. A frame numbered 0 names no number, and so is never the same frame.
pub(super) fn begins_another_tick(ran_as: Option<u64>, frame_number: u64) -> bool {
    ran_as.is_some_and(|ran_as| ran_as == 0 || ran_as != frame_number)
}

/// The members that ran each of the latest ticks of the beat.
#[derive(Default)]
pub(super) struct MembersOfTheLatestTicksOfTheBeat {
    /// Each member that ran the tick under way, by the frame it ran it as; 0
    /// for a frame that names no number.
    frame_of_each_in_the_one_under_way: BTreeMap<Arc<str>, u64>,
    in_the_one_before: BTreeSet<Arc<str>>,
    in_the_one_before_that: BTreeSet<Arc<str>>,
    /// Whether the next member to run anything begins the next tick.
    the_one_under_way_is_over: bool,
}

impl MembersOfTheLatestTicksOfTheBeat {
    /// Note the member `node_run_id` running its frame `frame_number`: another
    /// frame of a member that ran the tick under way begins the next. Those
    /// `shares_its_collection` says are in the collection it joins run that one
    /// with it, though they came before it and were noted in the one then under
    /// way: no collection holds two ticks of the beat.
    pub(super) fn note_a_member_runs(
        &mut self,
        node_run_id: &Arc<str>,
        frame_number: u64,
        shares_its_collection: impl Fn(&str) -> bool,
    ) {
        let begins_the_next = self.the_one_under_way_is_over
            || begins_another_tick(
                self.frame_of_each_in_the_one_under_way
                    .get(node_run_id)
                    .copied(),
                frame_number,
            );
        if begins_the_next {
            self.the_one_under_way_is_over = false;
            let (in_the_next, in_the_one_over): (BTreeMap<_, _>, BTreeMap<_, _>) =
                std::mem::take(&mut self.frame_of_each_in_the_one_under_way)
                    .into_iter()
                    .partition(|(member, _)| shares_its_collection(member));
            self.frame_of_each_in_the_one_under_way = in_the_next;
            self.in_the_one_before_that = std::mem::replace(
                &mut self.in_the_one_before,
                in_the_one_over.into_keys().collect(),
            );
        }
        self.frame_of_each_in_the_one_under_way
            .insert(Arc::clone(node_run_id), frame_number);
    }

    /// The tick under way is over though a member awaited in it never ran it:
    /// one that comes later runs the next.
    pub(super) fn end_the_one_under_way(&mut self) {
        self.the_one_under_way_is_over = true;
    }

    pub(super) fn has_run_the_one_under_way(&self, node_run_id: &str) -> bool {
        self.frame_of_each_in_the_one_under_way
            .contains_key(node_run_id)
    }

    /// Whether the member ran both ticks before the one under way.
    pub(super) fn ran_both_before(&self, node_run_id: &str) -> bool {
        self.in_the_one_before.contains(node_run_id)
            && self.in_the_one_before_that.contains(node_run_id)
    }

    /// Forget every tick the member ran, once it left.
    pub(super) fn forget(&mut self, node_run_id: &str) {
        self.frame_of_each_in_the_one_under_way.remove(node_run_id);
        self.in_the_one_before.remove(node_run_id);
        self.in_the_one_before_that.remove(node_run_id);
    }
}
