// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The value each pass list of a compile signals on the completion timeline
//! of each surface it writes: one it reserved, or one taken as the lists are
//! submitted.

use super::*;

use super::super::pass_lists_in_flight::SurfacesAPassListWrites;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;

/// The place of each list of `lists` that signals a completion timeline another
/// reserved a value on, with that other's place.
pub(super) fn lists_signaling_past_a_value_another_reserved(
    lists: &[PassListPrepared],
) -> Vec<(usize, usize)> {
    let signaled_by_each: Vec<Vec<SurfaceCompletionSignaled>> = lists
        .iter()
        .map(|list| {
            if list.submits_nothing() {
                return Vec::new();
            }
            SurfacesAPassListWrites::of_the_passes(&list.passes)
                .map(|writes| writes.completions_signaled)
                .unwrap_or_default()
        })
        .collect();
    lists
        .iter()
        .enumerate()
        .flat_map(|(reserving, list)| {
            signaled_by_each
                .iter()
                .enumerate()
                .filter(move |(signaling, signaled)| {
                    *signaling != reserving
                        && signaled.iter().any(|signaled| {
                            list.values_reserved
                                .value_on(&signaled.completion_timeline)
                                .is_some()
                        })
                })
                .map(move |(signaling, _)| (signaling, reserving))
        })
        .collect()
}

/// Give up each value a list of `lists` left until the rest are submitted
/// reserved on a surface another writes ahead of it: the other's value is past
/// the one reserved, which the queue would then be handed late. The list takes
/// a value after the other's as it is submitted.
pub(super) fn give_up_each_value_a_list_left_would_signal_out_of_turn(
    lists: &mut [PassListPrepared],
) {
    for place in 0..lists.len() {
        let list = &lists[place];
        if !list.is_left_until_the_rest_are_submitted() || list.values_reserved.is_empty() {
            continue;
        }
        let written_ahead_of_it: Vec<Arc<SurfaceCompletionTimeline>> = lists
            .iter()
            .enumerate()
            .filter(|(other, list)| {
                *other != place
                    && !list.submits_nothing()
                    && (*other < place || !list.is_left_until_the_rest_are_submitted())
            })
            .filter_map(|(_, list)| SurfacesAPassListWrites::of_the_passes(&list.passes).ok())
            .flat_map(|writes| writes.completions_signaled)
            .map(|signaled| signaled.completion_timeline)
            .collect();
        if lists[place]
            .values_reserved
            .give_up_those_on(&written_ahead_of_it)
        {
            tracing::warn!(
                "a pass list left out of its compile's submission gives up a completion value its \
                 tick was answered with: another list writes the surface ahead of it"
            );
        }
    }
}

/// Take the value each list of `lists` to be submitted signals on the completion
/// timeline of each surface it writes: the one it reserved, else one past
/// each a list before it in the submission takes; a list refused then is
/// refused, letting go in `latest_submissions` of what it reserved. A value
/// reserved may be below one a list before it takes: the submission signals
/// the highest once every list is done.
pub(super) fn take_the_completion_values_of_each_list(
    latest_submissions: &mut LatestSubmissionPerBatchDescriptorSet,
    lists: &mut [PassListPrepared],
) {
    let mut taken_by_the_lists_before: Vec<SurfaceCompletionSignaled> = Vec::new();
    for list in lists.iter_mut() {
        let Some((passes, values_reserved, through)) = list.passes_and_what_they_submit_through()
        else {
            continue;
        };
        match SurfacesAPassListWrites::of_the_passes(passes) {
            Ok(mut writes) => {
                for signaled in &mut writes.completions_signaled {
                    let reserved = values_reserved.value_on(&signaled.completion_timeline);
                    take_a_value_past_the_lists_before(
                        signaled,
                        reserved,
                        &mut taken_by_the_lists_before,
                    );
                }
                through.writes = Some(writes);
            }
            Err(refusal) => list.refuse_where_it_was_to_submit(latest_submissions, refusal),
        }
    }
}

/// Take for `signaled` the value `reserved` where its list reserved one, else
/// one past the highest a list before it took on its timeline, noting the
/// highest taken in `taken_by_the_lists_before`.
fn take_a_value_past_the_lists_before(
    signaled: &mut SurfaceCompletionSignaled,
    reserved: Option<u64>,
    taken_by_the_lists_before: &mut Vec<SurfaceCompletionSignaled>,
) {
    let taken_before = taken_by_the_lists_before
        .iter_mut()
        .find(|taken| taken.is_on(&signaled.completion_timeline));
    signaled.value = match (reserved, &taken_before) {
        (Some(reserved), _) => reserved,
        (None, Some(taken)) => signaled.value.max(taken.value + 1),
        (None, None) => signaled.value,
    };
    match taken_before {
        Some(taken) => taken.value = taken.value.max(signaled.value),
        None => taken_by_the_lists_before.push(signaled.clone()),
    }
}
