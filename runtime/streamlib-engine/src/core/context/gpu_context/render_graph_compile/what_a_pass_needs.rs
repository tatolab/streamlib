// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the accesses of one pass need of each resource together: once for a
//! whole resource where every one of them covers all of it, else of each
//! level and layer they name.

use std::collections::{BTreeMap, btree_map::Entry};

use super::scope_of_an_access::AccessScope;
use super::{GraphAccess, GraphResource, PassOfTheGraph, RenderGraphOfOneCompile};

/// What one pass needs of one resource.
pub(super) enum NeedsOfOneResource {
    /// Of every level and layer alike.
    OfTheWhole(AccessScope),
    /// Of just these subresources, each by its layer and level.
    OfEachSubresource(BTreeMap<(u32, u32), AccessScope>),
}

/// Each resource `pass` names, in rising order of its place among the
/// graph's, with what the pass's accesses need of it together; refused where
/// two of them need one subresource in two layouts, and where one names an
/// image as a buffer or a buffer as an image. `place_among_the_needs` holds
/// `None` for each of the graph's resources, and does again on success: one
/// buffer serves every pass.
pub(super) fn what_each_resource_needs(
    graph: &RenderGraphOfOneCompile,
    pass: &PassOfTheGraph,
    place_among_the_needs: &mut [Option<usize>],
) -> Result<Vec<(usize, NeedsOfOneResource)>, String> {
    let mut needs: Vec<(usize, NeedsOfOneResource)> = Vec::with_capacity(pass.accesses.len());
    for access in &pass.accesses {
        let resource = &graph.resources[access.resource];
        let scope = access.scope_over(resource);
        refuse_an_image_named_as_a_buffer_or_a_buffer_as_an_image(resource, &scope)?;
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
                *earlier = both_in_one_layout(resource, (0, 0), earlier, scope)?;
            }
            earlier => add_to_each_subresource(earlier, access, resource, scope)?,
        }
    }
    for (resource, _) in &needs {
        place_among_the_needs[*resource] = None;
    }
    needs.sort_unstable_by_key(|(resource, _)| *resource);
    Ok(needs)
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
) -> Result<(), String> {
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
                let together = both_in_one_layout(resource, subresource, noted.get(), scope)?;
                noted.insert(together);
            }
        }
    }
    *earlier = NeedsOfOneResource::OfEachSubresource(scopes);
    Ok(())
}

/// What `earlier` and `scope` need together of the `(layer, level)`
/// `subresource` of `resource`; refused where they need it in two layouts.
fn both_in_one_layout(
    resource: &GraphResource,
    (layer, level): (u32, u32),
    earlier: &AccessScope,
    scope: AccessScope,
) -> Result<AccessScope, String> {
    if earlier.layout != scope.layout {
        return Err(format!(
            "level {level} of layer {layer} of {:?} is named in two layouts",
            resource.name
        ));
    }
    Ok(earlier.together_with(scope))
}

fn refuse_an_image_named_as_a_buffer_or_a_buffer_as_an_image(
    resource: &GraphResource,
    scope: &AccessScope,
) -> Result<(), String> {
    if resource.is_an_image() == scope.layout.is_some() {
        return Ok(());
    }
    let (is, named_as) = if resource.is_an_image() {
        ("an image", "a buffer")
    } else {
        ("a buffer", "an image")
    };
    Err(format!(
        "{:?} is {is}, and the pass names it as {named_as}",
        resource.name
    ))
}
