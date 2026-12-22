// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the accesses of one pass need of each resource together: once for a
//! whole resource where every one of them covers all of it, else of each
//! level and layer they name.

use std::collections::{BTreeMap, btree_map::Entry};

use super::kept_for_each_subresource::Reached;
use super::scope_of_an_access::AccessScope;
use super::{
    GraphAccess, GraphResource, PassOfTheGraph, RenderGraphOfOneCompile, WhatIsWrongWithAnAccess,
    WhyAPassIsRefused,
};

/// What one pass needs of each resource it names, in rising order of the
/// resource's place among the graph's.
pub(super) struct NeedsOfAPass(Vec<(usize, NeedsOfOneResource)>);

impl NeedsOfAPass {
    /// Each resource by its place among the graph's, what the pass reaches of
    /// it, and what it needs there.
    pub(super) fn each(&self) -> impl Iterator<Item = (usize, Reached, &AccessScope)> {
        self.0.iter().flat_map(|(resource, needs)| {
            needs
                .each()
                .map(move |(reached, scope)| (*resource, reached, scope))
        })
    }

    /// Whether neither this pass nor the one needing `other` writes a
    /// subresource the other names, so that they may run in either order.
    pub(super) fn may_run_in_either_order_with(&self, other: &Self) -> bool {
        self.0.iter().all(|(resource, needs)| {
            let Ok(place) = other.0.binary_search_by_key(resource, |(named, _)| *named) else {
                return true;
            };
            needs.each().all(|(reached, scope)| {
                other.0[place].1.each().all(|(reached_too, scope_too)| {
                    !reached.overlaps(reached_too)
                        || !(scope.writes_anything() || scope_too.writes_anything())
                })
            })
        })
    }
}

/// What one pass needs of one resource.
enum NeedsOfOneResource {
    /// Of every level and layer alike.
    OfTheWhole(AccessScope),
    /// Of just these subresources, each by its layer and level.
    OfEachSubresource(BTreeMap<(u32, u32), AccessScope>),
}

impl NeedsOfOneResource {
    fn each(&self) -> impl Iterator<Item = (Reached, &AccessScope)> {
        let (whole, parts) = match self {
            Self::OfTheWhole(scope) => (Some((Reached::TheWhole, scope)), None),
            Self::OfEachSubresource(scopes) => (None, Some(scopes)),
        };
        whole.into_iter().chain(
            parts
                .into_iter()
                .flatten()
                .map(|(subresource, scope)| (Reached::OneSubresource(*subresource), scope)),
        )
    }
}

/// What the accesses of `pass` need of each resource together; refused where
/// two of them need one subresource in two layouts, and where one names an
/// image as a buffer or a buffer as an image. `place_among_the_needs` holds
/// `None` for each of the graph's resources, and does again on success: one
/// buffer serves every pass.
pub(super) fn what_the_pass_needs(
    graph: &RenderGraphOfOneCompile,
    pass: &PassOfTheGraph,
    place_among_the_needs: &mut [Option<usize>],
) -> Result<NeedsOfAPass, WhyAPassIsRefused> {
    let mut needs: Vec<(usize, NeedsOfOneResource)> = Vec::with_capacity(pass.accesses.len());
    for access in &pass.accesses {
        let resource = &graph.resources[access.resource];
        let scope = access.scope_over(resource);
        refuse_an_image_named_as_a_buffer_or_a_buffer_as_an_image(graph, access.resource, &scope)?;
        let Some(place) = place_among_the_needs[access.resource] else {
            place_among_the_needs[access.resource] = Some(needs.len());
            needs.push((
                access.resource,
                needs_of_one_access(access, resource, scope),
            ));
            continue;
        };
        match &mut needs[place].1 {
            NeedsOfOneResource::OfTheWhole(earlier) if access.covers_the_whole_of(resource) => {
                *earlier = both_in_one_layout(access.resource, (0, 0), earlier, scope)?;
            }
            earlier => add_to_each_subresource(earlier, access, resource, scope)?,
        }
    }
    for (resource, _) in &needs {
        place_among_the_needs[*resource] = None;
    }
    needs.sort_unstable_by_key(|(resource, _)| *resource);
    Ok(NeedsOfAPass(needs))
}

fn needs_of_one_access(
    access: &GraphAccess,
    resource: &GraphResource,
    scope: AccessScope,
) -> NeedsOfOneResource {
    if access.covers_the_whole_of(resource) {
        NeedsOfOneResource::OfTheWhole(scope)
    } else {
        NeedsOfOneResource::OfEachSubresource(
            access
                .subresources_of(resource)
                .map(|subresource| (subresource, scope))
                .collect(),
        )
    }
}

/// Add `scope` to what `earlier` needs of each subresource `access` names,
/// told apart from here on where `earlier` needed the whole alike.
fn add_to_each_subresource(
    earlier: &mut NeedsOfOneResource,
    access: &GraphAccess,
    resource: &GraphResource,
    scope: AccessScope,
) -> Result<(), WhyAPassIsRefused> {
    let mut scopes = match earlier {
        NeedsOfOneResource::OfTheWhole(whole) => resource
            .every_subresource()
            .map(|subresource| (subresource, *whole))
            .collect(),
        NeedsOfOneResource::OfEachSubresource(scopes) => std::mem::take(scopes),
    };
    for subresource in access.subresources_of(resource) {
        match scopes.entry(subresource) {
            Entry::Vacant(first) => {
                first.insert(scope);
            }
            Entry::Occupied(mut noted) => {
                let together =
                    both_in_one_layout(access.resource, subresource, noted.get(), scope)?;
                noted.insert(together);
            }
        }
    }
    *earlier = NeedsOfOneResource::OfEachSubresource(scopes);
    Ok(())
}

/// What `earlier` and `scope` need together of the `(layer, level)`
/// `subresource` of the resource at `place`; refused where they need it in two
/// layouts.
fn both_in_one_layout(
    place: usize,
    (layer, level): (u32, u32),
    earlier: &AccessScope,
    scope: AccessScope,
) -> Result<AccessScope, WhyAPassIsRefused> {
    if earlier.layout != scope.layout {
        return Err(WhyAPassIsRefused {
            resource: place,
            what: WhatIsWrongWithAnAccess::NamedInTwoLayouts { level, layer },
        });
    }
    Ok(earlier.together_with(scope))
}

fn refuse_an_image_named_as_a_buffer_or_a_buffer_as_an_image(
    graph: &RenderGraphOfOneCompile,
    place: usize,
    scope: &AccessScope,
) -> Result<(), WhyAPassIsRefused> {
    let resource = &graph.resources[place];
    if resource.is_an_image() == scope.layout.is_some() {
        return Ok(());
    }
    Err(WhyAPassIsRefused {
        resource: place,
        what: if resource.is_an_image() {
            WhatIsWrongWithAnAccess::AnImageNamedAsABuffer
        } else {
            WhatIsWrongWithAnAccess::ABufferNamedAsAnImage
        },
    })
}
