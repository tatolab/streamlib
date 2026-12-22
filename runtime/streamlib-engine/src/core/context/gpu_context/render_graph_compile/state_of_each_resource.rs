// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the passes so far left one resource in: once for the whole of it
//! while its levels and layers are all alike, and of each once a pass
//! reaches only some of them.

use super::barrier_planning::{BarrierBatchBeingPlanned, OneTransition};
use super::scope_of_an_access::AccessScope;
use super::{BarrierNeeded, GraphResource, GraphResourceKey, SubresourceState};

/// What the passes so far left one subresource in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SubresourceStateAndWhetherWritten {
    state: SubresourceState,
    /// Kept beside the state: a read moves a layout and writes nothing.
    written: bool,
}

impl SubresourceStateAndWhetherWritten {
    /// Take the barrier `scope` needs, and leave it as the access does.
    fn accessed_by(&mut self, scope: &AccessScope) -> Option<BarrierNeeded> {
        self.written |= scope.writes_anything();
        let barrier = self.state.barrier_before(scope);
        self.state.after(scope, barrier.as_ref());
        barrier
    }
}

/// What of its resource one barrier covers.
#[derive(Clone, Copy)]
enum Reached {
    TheWhole,
    /// By its layer and level.
    OneSubresource((u32, u32)),
}

/// What the passes so far left one resource in.
pub(super) enum StateOfOneResource {
    AlikeThroughout(SubresourceStateAndWhetherWritten),
    /// By [`GraphResource::subresource_index`].
    OfEachSubresource(Vec<SubresourceStateAndWhetherWritten>),
}

impl StateOfOneResource {
    pub(super) fn as_it_enters(resource: &GraphResource) -> Self {
        Self::AlikeThroughout(SubresourceStateAndWhetherWritten {
            state: resource.entry,
            written: !resource.entry.was_never_written(),
        })
    }

    fn each(&self) -> &[SubresourceStateAndWhetherWritten] {
        match self {
            Self::AlikeThroughout(alike) => std::slice::from_ref(alike),
            Self::OfEachSubresource(each) => each,
        }
    }

    /// The state of the `(layer, level)` `subresource` of `resource`, told
    /// apart from any others from here on.
    fn told_apart(
        &mut self,
        resource: &GraphResource,
        (layer, level): (u32, u32),
    ) -> &mut SubresourceStateAndWhetherWritten {
        if let Self::AlikeThroughout(alike) = *self
            && resource.subresource_count() > 1
        {
            *self = Self::OfEachSubresource(vec![alike; resource.subresource_count()]);
        }
        match self {
            Self::AlikeThroughout(alike) => alike,
            Self::OfEachSubresource(each) => &mut each[resource.subresource_index(level, layer)],
        }
    }

    /// Add to `batch` the barriers `scope`, an access of the whole of
    /// `resource`, needs, and leave the resource as the access does.
    pub(super) fn access_the_whole(
        &mut self,
        resource: &GraphResource,
        scope: &AccessScope,
        batch: &mut BarrierBatchBeingPlanned,
    ) {
        match self {
            Self::AlikeThroughout(alike) => {
                if let Some(barrier) = alike.accessed_by(scope) {
                    add_to_the_batch(batch, resource, Reached::TheWhole, &barrier);
                }
            }
            Self::OfEachSubresource(each) => {
                for (layer, level) in resource.every_subresource() {
                    let state = &mut each[resource.subresource_index(level, layer)];
                    if let Some(barrier) = state.accessed_by(scope) {
                        add_to_the_batch(
                            batch,
                            resource,
                            Reached::OneSubresource((layer, level)),
                            &barrier,
                        );
                    }
                }
                if let [first, rest @ ..] = each.as_slice()
                    && rest.iter().all(|state| state == first)
                {
                    *self = Self::AlikeThroughout(*first);
                }
            }
        }
    }

    /// Add to `batch` the barrier `scope`, an access of the `(layer, level)`
    /// `subresource` of `resource`, needs, and leave it as the access does.
    pub(super) fn access_one_subresource(
        &mut self,
        resource: &GraphResource,
        subresource: (u32, u32),
        scope: &AccessScope,
        batch: &mut BarrierBatchBeingPlanned,
    ) {
        if let Some(barrier) = self.told_apart(resource, subresource).accessed_by(scope) {
            add_to_the_batch(
                batch,
                resource,
                Reached::OneSubresource(subresource),
                &barrier,
            );
        }
    }

    pub(super) fn leave_one_subresource_in(
        &mut self,
        resource: &GraphResource,
        subresource: (u32, u32),
        state: SubresourceState,
    ) {
        self.told_apart(resource, subresource).state = state;
    }

    pub(super) fn holds_anything_written(&self) -> bool {
        self.each().iter().any(|subresource| subresource.written)
    }

    /// Whether anything wrote the `(layer, level)` subresource of `resource`.
    pub(super) fn was_written_at(
        &self,
        resource: &GraphResource,
        (layer, level): (u32, u32),
    ) -> bool {
        match self {
            Self::AlikeThroughout(alike) => alike.written,
            Self::OfEachSubresource(each) => each[resource.subresource_index(level, layer)].written,
        }
    }

    pub(super) fn is_in_more_than_one_layout(&self) -> bool {
        let each = self.each();
        each.iter()
            .any(|subresource| subresource.state.layout != each[0].state.layout)
    }

    pub(super) fn standing_for_every_subresource(&self) -> SubresourceState {
        SubresourceState::standing_for_every_one_of(self.each().iter().map(|each| each.state))
    }
}

/// Add `barrier`, over what `reached` says of `resource`, to `batch`.
fn add_to_the_batch(
    batch: &mut BarrierBatchBeingPlanned,
    resource: &GraphResource,
    reached: Reached,
    barrier: &BarrierNeeded,
) {
    match (resource.key, barrier.layouts) {
        (GraphResourceKey::Image(image), Some(layouts)) => {
            let transition = OneTransition {
                image,
                aspect: resource.aspect,
                src: barrier.src,
                dst: barrier.dst,
                layouts,
            };
            match reached {
                Reached::TheWhole => batch.add_whole_image(
                    transition,
                    0..resource.mip_levels,
                    0..resource.array_layers,
                ),
                Reached::OneSubresource(subresource) => {
                    batch.add_image_subresource(transition, subresource);
                }
            }
        }
        (GraphResourceKey::Image(image), None) => debug_assert!(
            false,
            "a barrier over image {image} with no layout, refused before any is planned"
        ),
        (GraphResourceKey::Buffer(buffer), _) => batch.add_buffer(buffer, barrier),
    }
}
