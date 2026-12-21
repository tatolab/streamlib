// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The order the graph's passes may run in: every pass after each pass
//! whose writes it reads, whose reads it overwrites, or whose writes it
//! overwrites, as the graph holds them.

use super::super::pass_declaration::{
    DependencyOver, PassIndex, SubresourceTouched, dependency_edges_over,
};
use super::{GraphResourceKey, RenderGraphOfOneCompile, scope_of_an_access::scope_of};

/// One subresource of the graph: a resource by its place among the graph's,
/// and a level of a layer of it.
type GraphSubresource = (usize, u32, u32);

/// Every dependency between the graph's passes, by the place of each among
/// the graph's, each over the resource it orders them by.
pub(crate) fn dependencies_between_the_passes(
    graph: &RenderGraphOfOneCompile,
) -> Vec<DependencyOver<usize>> {
    let touched_by_each_pass: Vec<Vec<SubresourceTouched<GraphSubresource>>> = graph
        .passes
        .iter()
        .map(|pass| {
            pass.accesses
                .iter()
                .flat_map(|access| {
                    let resource = &graph.resources[access.resource];
                    let is_an_image = matches!(resource.key, GraphResourceKey::Image(_));
                    let scope = scope_of(access.kind, access.shader_stages, is_an_image);
                    let reads = !scope.reads.is_nothing();
                    let writes = scope.writes_anything();
                    let (levels, layers) = if is_an_image {
                        (access.levels.clone(), access.layers.clone())
                    } else {
                        (0..1, 0..1)
                    };
                    layers.flat_map(move |layer| {
                        levels.clone().map(move |level| SubresourceTouched {
                            subresource: (access.resource, level, layer),
                            reads,
                            writes,
                        })
                    })
                })
                .collect()
        })
        .collect();
    dependency_edges_over(&touched_by_each_pass, |subresource| subresource.0)
}

/// Whether `order` runs every pass of the graph once, each after every pass
/// `dependencies` say it must follow.
pub(crate) fn keeps_every_dependency(
    pass_count: usize,
    dependencies: &[DependencyOver<usize>],
    order: &[usize],
) -> bool {
    let mut place_of = vec![usize::MAX; pass_count];
    for (place, pass) in order.iter().enumerate() {
        if *pass >= pass_count || place_of[*pass] != usize::MAX {
            return false;
        }
        place_of[*pass] = place;
    }
    order.len() == pass_count
        && dependencies.iter().all(|dependency| {
            place_of[index_of(dependency.from)] < place_of[index_of(dependency.to)]
        })
}

/// The place among the graph's of the pass `index` names.
pub(crate) fn index_of(index: PassIndex) -> usize {
    index.value() as usize
}
