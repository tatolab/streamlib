// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The draws that only test a depth target and find it holding nothing.

use std::borrow::Cow;
use std::collections::HashSet;

use super::state_of_each_resource::StateOfOneResource;
use super::{GraphAccessKind, RenderGraphOfOneCompile, TargetLoad, TargetStore};

/// `graph` run in `order`, each draw that only tests a depth target nothing
/// has written by then writing it instead: such a target is cleared to the
/// depth the test lets every first fragment pass against, and what is drawn
/// after it is ordered after the clear.
pub(super) fn with_each_clear_of_depth_nothing_wrote_a_write<'graph>(
    graph: &'graph RenderGraphOfOneCompile,
    order: &[usize],
) -> Cow<'graph, RenderGraphOfOneCompile> {
    let only_tested: HashSet<usize> = graph
        .passes
        .iter()
        .flat_map(|pass| &pass.accesses)
        .filter(|access| access.kind == GraphAccessKind::DepthTargetOnlyTested)
        .map(|access| access.resource)
        .collect();
    if only_tested.is_empty() {
        return Cow::Borrowed(graph);
    }
    let mut written: HashSet<(usize, (u32, u32))> = HashSet::new();
    for &index in &only_tested {
        let resource = &graph.resources[index];
        let entering = StateOfOneResource::as_it_enters(resource);
        written.extend(
            resource
                .every_subresource()
                .filter(|subresource| entering.was_written_at(resource, *subresource))
                .map(|subresource| (index, subresource)),
        );
    }
    let mut run = Cow::Borrowed(graph);
    for &pass in order {
        for (place, access) in graph.passes[pass].accesses.iter().enumerate() {
            if !only_tested.contains(&access.resource) {
                continue;
            }
            let is_only_tested = access.kind == GraphAccessKind::DepthTargetOnlyTested;
            if !is_only_tested && !access.kind.writes() {
                continue;
            }
            let mut any_is_first_written_here = false;
            for subresource in access.subresources_of(&graph.resources[access.resource]) {
                any_is_first_written_here |= written.insert((access.resource, subresource));
            }
            if is_only_tested && any_is_first_written_here {
                run.to_mut().passes[pass].accesses[place].kind = GraphAccessKind::DepthTarget {
                    load: TargetLoad::Keep,
                    store: TargetStore::Keep,
                };
            }
        }
    }
    run
}
