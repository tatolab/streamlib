// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The dependencies between a list's passes, from their declared reads and
//! writes alone.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "only the module's tests call the dependency edges"
    )
)]

use std::collections::HashMap;

use super::{
    DeclaredResourceKind, HistoryView, PassDeclaration, PassIndex, ResourceIndex, ResourceTable,
};

/// What a later pass must wait for an earlier one over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum DependencyHazard {
    /// The later pass reads what the earlier one wrote.
    ReadAfterWrite,
    /// The later pass writes what the earlier one read, which it must not
    /// overwrite before the read.
    WriteAfterRead,
    /// The later pass writes what the earlier one wrote, with nothing reading
    /// it between, so the later write lands last.
    WriteAfterWrite,
}

/// `to` runs after `from` over `resource`, for `hazard`. The barriers come
/// from each access's own state as the recorder records it, so an edge names
/// no subresource range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PassDependency {
    pub(crate) from: PassIndex,
    pub(crate) to: PassIndex,
    pub(crate) resource: ResourceIndex,
    /// Which texture of a temporal history resource the edge is over, so the
    /// two views' edges stay apart; `None` for every other class.
    pub(crate) history: Option<HistoryView>,
    pub(crate) hazard: DependencyHazard,
}

/// One mip level of one array layer of one view of a resource: what a write
/// replaces and a read depends on. A buffer is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Subresource {
    resource: ResourceIndex,
    history: Option<HistoryView>,
    mip_level: u32,
    array_layer: u32,
}

/// What the passes so far did to one subresource: the latest to write it,
/// and every pass to read it since.
#[derive(Debug, Default)]
struct SubresourceSoFar {
    latest_writer: Option<PassIndex>,
    readers_since_the_write: Vec<PassIndex>,
}

/// Every dependency between `passes`, by the later pass, then its accesses in
/// order, then each subresource an access names in order of level within
/// layer, each edge once.
///
/// A read depends on the latest write of each subresource it reads. A write
/// depends on every read of each subresource since its latest write, and on
/// that write itself where nothing read it between. A read of the previous
/// view of a temporal history resource depends on nothing in the list: the
/// frame before wrote it.
pub(super) fn dependency_edges_of(
    resources: &ResourceTable,
    passes: &[PassDeclaration],
) -> Vec<PassDependency> {
    let touched: Vec<Vec<SubresourceTouched<Subresource>>> = passes
        .iter()
        .map(|pass| {
            pass.accesses
                .iter()
                .flat_map(|access| {
                    let (reads, writes) = (access.usage.reads(), access.usage.writes());
                    subresources_of(resources, access)
                        .into_iter()
                        .map(move |subresource| SubresourceTouched {
                            subresource,
                            reads,
                            writes,
                        })
                })
                .collect()
        })
        .collect();
    dependency_edges_over(&touched, |subresource| {
        (subresource.resource, subresource.history)
    })
    .into_iter()
    .map(|edge| PassDependency {
        from: edge.from,
        to: edge.to,
        resource: edge.over.0,
        history: edge.over.1,
        hazard: edge.hazard,
    })
    .collect()
}

/// One subresource a pass touches, and whether it reads and writes it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SubresourceTouched<Subresource> {
    pub(crate) subresource: Subresource,
    pub(crate) reads: bool,
    pub(crate) writes: bool,
}

/// `to` runs after `from` over what `over` names, for `hazard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct DependencyOver<Over> {
    pub(crate) from: PassIndex,
    pub(crate) to: PassIndex,
    pub(crate) over: Over,
    pub(crate) hazard: DependencyHazard,
}

/// Every dependency between passes that touch `touched_by_each_pass`, in
/// order of the later pass, then of what it touches, each edge once as
/// `over_of` names its subresource: the one derivation of read-after-write,
/// write-after-read and write-after-write edges, for a list's declarations
/// and for a compiled graph's subresources alike.
pub(crate) fn dependency_edges_over<Subresource, Over>(
    touched_by_each_pass: &[Vec<SubresourceTouched<Subresource>>],
    over_of: impl Fn(&Subresource) -> Over,
) -> Vec<DependencyOver<Over>>
where
    Subresource: Copy + Eq + std::hash::Hash,
    Over: Copy + Eq,
{
    let mut so_far: HashMap<Subresource, SubresourceSoFar> = HashMap::new();
    let mut edges: Vec<DependencyOver<Over>> = Vec::new();
    let mut add = |edge: DependencyOver<Over>| {
        if edge.from != edge.to && !edges.contains(&edge) {
            edges.push(edge);
        }
    };
    for (pass_position, touched) in touched_by_each_pass.iter().enumerate() {
        let to = PassIndex::new(
            u32::try_from(pass_position).expect("a list holds fewer passes than a u32 counts"),
        );
        for touch in touched {
            let subresource_so_far = so_far.entry(touch.subresource).or_default();
            let over = over_of(&touch.subresource);
            let edge = |from: PassIndex, hazard: DependencyHazard| DependencyOver {
                from,
                to,
                over,
                hazard,
            };
            if touch.reads
                && let Some(writer) = subresource_so_far.latest_writer
            {
                add(edge(writer, DependencyHazard::ReadAfterWrite));
            }
            if touch.writes {
                let earlier_readers: Vec<PassIndex> = subresource_so_far
                    .readers_since_the_write
                    .iter()
                    .copied()
                    .filter(|reader| *reader != to)
                    .collect();
                if !earlier_readers.is_empty() {
                    for reader in earlier_readers {
                        add(edge(reader, DependencyHazard::WriteAfterRead));
                    }
                } else if !touch.reads
                    && let Some(writer) = subresource_so_far.latest_writer
                {
                    add(edge(writer, DependencyHazard::WriteAfterWrite));
                }
                subresource_so_far.latest_writer = Some(to);
                subresource_so_far.readers_since_the_write.clear();
            } else if subresource_so_far.readers_since_the_write.last() != Some(&to) {
                subresource_so_far.readers_since_the_write.push(to);
            }
        }
    }
    edges
}

/// Each subresource `access` names, in order of level within layer; a
/// buffer's one.
fn subresources_of(resources: &ResourceTable, access: &super::ResourceAccess) -> Vec<Subresource> {
    let one_of = |mip_level, array_layer| Subresource {
        resource: access.resource,
        history: access.history,
        mip_level,
        array_layer,
    };
    let is_a_texture = resources
        .get(access.resource)
        .is_some_and(|resource| resource.kind() == DeclaredResourceKind::Texture);
    if !is_a_texture {
        return vec![one_of(0, 0)];
    }
    access
        .subresources
        .array_layers
        .clone()
        .flat_map(|array_layer| {
            access
                .subresources
                .mip_levels
                .clone()
                .map(move |mip_level| one_of(mip_level, array_layer))
        })
        .collect()
}
