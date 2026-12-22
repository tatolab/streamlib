// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What each pass reads and what a graph leaves, run as declared and run as
//! compiled: a pass moved, left out or not stored changes neither.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use streamlib_consumer_rhi::VulkanLayout;

use super::super::{
    AfterTheGraph, CompiledRenderGraph, GraphResourceKey, RenderGraphOfOneCompile, TargetStore,
};
use super::reference_checker::{
    SubresourceKey, holds_something_as_it_enters, subresource_drawn, subresources_named,
    targets_named,
};
use crate::vulkan::rhi::AttachmentStore;

/// What a subresource holds, told apart by the passes that wrote it and what
/// each of them read.
type Contents = u64;

/// What a subresource holds once nothing says what: no pass wrote it, or what
/// one wrote was thrown away.
const NOTHING_SAID: Contents = 0;

/// What running a graph's passes in one order read and left.
struct WhatARunReadAndLeft {
    /// What each pass that ran found in every subresource it reads.
    read_by_each_pass: BTreeMap<usize, Vec<(SubresourceKey, Contents)>>,
    left: BTreeMap<SubresourceKey, Contents>,
    /// Each subresource holding any of what its pass declared not kept, no
    /// pass having read it since.
    declared_not_kept: BTreeSet<SubresourceKey>,
}

/// Run `graph`'s passes in the order declared, or as `compiled` runs them and
/// throwing away what it does.
fn run(
    graph: &RenderGraphOfOneCompile,
    compiled: Option<&CompiledRenderGraph>,
) -> WhatARunReadAndLeft {
    let mut left: BTreeMap<SubresourceKey, Contents> = BTreeMap::new();
    for (index, resource) in graph.resources.iter().enumerate() {
        for layer in 0..resource.array_layers {
            for level in 0..resource.mip_levels {
                let key = (index, level, layer);
                let entering = if holds_something_as_it_enters(resource) {
                    hashed(&key)
                } else {
                    NOTHING_SAID
                };
                left.insert(key, entering);
            }
        }
    }
    let declared: Vec<usize> = (0..graph.passes.len()).collect();
    let order = compiled.map_or(&declared, |compiled| &compiled.order);
    let mut read_by_each_pass = BTreeMap::new();
    let mut declared_not_kept = BTreeSet::new();
    for (place, &pass_index) in order.iter().enumerate() {
        if let Some(compiled) = compiled {
            throw_away_what_the_barriers_discard(graph, compiled, place, &mut left);
        }
        let pass = &graph.passes[pass_index];
        let mut reads = Vec::new();
        let mut writes = Vec::new();
        for access in &pass.accesses {
            let (scope, keys) = subresources_named(graph, access);
            for key in keys {
                if scope.reads.accesses.0 != 0 {
                    reads.push((key, left[&key]));
                }
                if scope.writes.accesses.0 != 0 {
                    writes.push((key, (!scope.discards).then(|| left[&key])));
                }
            }
        }
        for (key, drawn_over) in writes {
            left.insert(key, hashed(&(pass_index, key, &reads, drawn_over)));
            let read_too = reads.iter().any(|(read, _)| *read == key);
            if drawn_over.is_none() || read_too {
                declared_not_kept.remove(&key);
            }
        }
        for (target, _, store) in targets_named(pass) {
            if store == TargetStore::Discard {
                declared_not_kept.insert(subresource_drawn(target));
            }
        }
        read_by_each_pass.insert(pass_index, reads);
        let scope_ending_here = compiled
            .into_iter()
            .flat_map(|compiled| &compiled.rendering_scopes)
            .find(|scope| scope.passes.end == place + 1);
        if let Some(scope) = scope_ending_here {
            for ((target, ..), stored) in targets_named(pass).into_iter().zip(&scope.stores) {
                if *stored == AttachmentStore::NotStored {
                    left.insert(subresource_drawn(target), NOTHING_SAID);
                }
            }
        }
    }
    WhatARunReadAndLeft {
        read_by_each_pass,
        left,
        declared_not_kept,
    }
}

/// Throw away what each barrier before the pass at `place` moves out of
/// `UNDEFINED`.
fn throw_away_what_the_barriers_discard(
    graph: &RenderGraphOfOneCompile,
    compiled: &CompiledRenderGraph,
    place: usize,
    left: &mut BTreeMap<SubresourceKey, Contents>,
) {
    for barrier in &compiled.barriers_before[place].images {
        if barrier.old_layout != VulkanLayout::UNDEFINED {
            continue;
        }
        let resource = graph
            .resources
            .iter()
            .position(|resource| resource.key == GraphResourceKey::Image(barrier.image))
            .expect("a barrier names a resource of the graph");
        for layer in barrier.layers.clone() {
            for level in barrier.levels.clone() {
                left.insert((resource, level, layer), NOTHING_SAID);
            }
        }
    }
}

fn hashed(what: &impl Hash) -> Contents {
    let mut hasher = DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}

/// Check that every pass `compiled` runs reads what it reads as declared, and
/// that what the graph leaves for later work is what it leaves as declared.
pub(super) fn check_what_each_pass_reads_and_the_graph_leaves(
    graph: &RenderGraphOfOneCompile,
    compiled: &CompiledRenderGraph,
) -> Result<(), String> {
    let as_declared = run(graph, None);
    let as_compiled = run(graph, Some(compiled));
    if as_compiled.read_by_each_pass.len() != compiled.order.len() {
        return Err("a pass runs twice".to_owned());
    }
    for (pass, read) in &as_compiled.read_by_each_pass {
        if *read != as_declared.read_by_each_pass[pass] {
            return Err(format!(
                "{} reads other than it does as declared",
                graph.passes[*pass].name
            ));
        }
    }
    for (key, left) in &as_compiled.left {
        let resource = &graph.resources[key.0];
        let may_differ = match resource.after_the_graph {
            AfterTheGraph::HeldForThePassesAlone => true,
            AfterTheGraph::KeptAsLeft => as_declared.declared_not_kept.contains(key),
            AfterTheGraph::LeftForLaterReaders => false,
        };
        if !may_differ && *left != as_declared.left[key] {
            return Err(format!(
                "{} is left holding other than as declared, at {key:?}",
                resource.name
            ));
        }
    }
    Ok(())
}
