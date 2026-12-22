// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which raster passes draw in one rendering scope, and what each scope
//! stores of its targets as it ends.

use std::ops::Range;

use super::what_a_pass_needs::NeedsOfAPass;
use super::what_is_read_after::{ReadAfter, WhatIsReadAfter};
use super::{
    GraphAccess, GraphAccessKind, GraphPassKind, PassOfTheGraph, RenderGraphOfOneCompile,
    TargetLoad, TargetStore,
};
use crate::vulkan::rhi::AttachmentStore;

/// Raster passes recorded in one rendering scope: its first pass starts the
/// targets, and every pass after draws over what the one before it drew.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RenderingScope {
    /// The passes, by their places in the compiled order.
    pub(crate) passes: Range<usize>,
    /// What is stored of each target, in the order its passes name them.
    pub(crate) stores: Vec<AttachmentStore>,
}

/// Each target `pass` draws into, how it starts and what it stores.
pub(super) fn targets_of(
    pass: &PassOfTheGraph,
) -> impl Iterator<Item = (&GraphAccess, TargetLoad, TargetStore)> {
    pass.accesses.iter().filter_map(|access| match access.kind {
        GraphAccessKind::ColorTarget { load, store }
        | GraphAccessKind::DepthTarget { load, store } => Some((access, load, store)),
        _ => None,
    })
}

/// Whether `later` draws over just what `earlier` drew: the same targets, at
/// least one, over the same extent, each kept.
pub(super) fn draws_over_what_the_other_drew(
    later: &PassOfTheGraph,
    earlier: &PassOfTheGraph,
) -> bool {
    let (GraphPassKind::Raster { extent }, GraphPassKind::Raster { extent: drawn }) =
        (later.kind, earlier.kind)
    else {
        return false;
    };
    let mut targets_drawn = targets_of(earlier).map(|(access, ..)| access.what_it_names());
    let mut any = false;
    let each_kept = targets_of(later).all(|(access, load, _)| {
        any = true;
        load.reads_what_it_held() && targets_drawn.next() == Some(access.what_it_names())
    });
    extent == drawn && any && each_kept && targets_drawn.next().is_none()
}

/// Each of `scopes`, the places in `order` its passes run at, with what it
/// stores of its targets, `graph`'s passes run in `order`: what a known reader
/// reads after it, whatever its last pass declared, and what later work
/// perhaps reads, unless that pass declared nothing would.
pub(super) fn storing_what_is_read_after(
    graph: &RenderGraphOfOneCompile,
    needs_of_each_pass: &[NeedsOfAPass],
    order: &[usize],
    scopes: Vec<Range<usize>>,
) -> Vec<RenderingScope> {
    let mut read_after = WhatIsReadAfter::the_graph(graph);
    let mut storing_last_first = Vec::with_capacity(scopes.len());
    let mut scopes_left = scopes.into_iter().rev().peekable();
    for (place, &pass_index) in order.iter().enumerate().rev() {
        if let Some(passes) = scopes_left.next_if(|passes| passes.end == place + 1) {
            let stores = targets_of(&graph.passes[pass_index])
                .map(
                    |(access, _, store)| match (read_after.what(access), store) {
                        (ReadAfter::ByAKnownReader, _)
                        | (ReadAfter::PerhapsOnceTheGraphIsDone, TargetStore::Keep) => {
                            AttachmentStore::Stored
                        }
                        (ReadAfter::PerhapsOnceTheGraphIsDone, TargetStore::Discard)
                        | (ReadAfter::ByNothing, _) => AttachmentStore::NotStored,
                    },
                )
                .collect();
            storing_last_first.push(RenderingScope { passes, stores });
        }
        read_after.step_back_over(&needs_of_each_pass[pass_index]);
    }
    storing_last_first.reverse();
    storing_last_first
}
