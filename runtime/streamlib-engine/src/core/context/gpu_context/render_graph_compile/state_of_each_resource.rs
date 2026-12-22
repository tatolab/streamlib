// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the passes so far left one resource in.

use super::barrier_planning::{BarrierBatchBeingPlanned, OneTransition};
use super::kept_for_each_subresource::{KeptForEachSubresource, Reached};
use super::scope_of_an_access::AccessScope;
use super::{
    BarrierNeeded, GraphResource, RenderGraphOfOneCompile, SubresourceState, SubresourcesWritten,
};

/// What the passes so far left one subresource in.
#[derive(Clone, Copy, PartialEq, Eq)]
struct SubresourceStateAndWhetherWritten {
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

/// What the passes so far left one resource in.
pub(super) struct StateOfOneResource(KeptForEachSubresource<SubresourceStateAndWhetherWritten>);

impl StateOfOneResource {
    pub(super) fn as_it_enters(resource: &GraphResource) -> Self {
        let entering = |written| SubresourceStateAndWhetherWritten {
            state: resource.entry,
            written: written && resource.may_be_read_as_it_enters(),
        };
        Self(match &resource.written_before {
            SubresourcesWritten::AsTheirStateSays => KeptForEachSubresource::AlikeThroughout(
                entering(!resource.entry.was_never_written()),
            ),
            SubresourcesWritten::Each(each_written) => {
                debug_assert_eq!(each_written.len(), resource.subresource_count());
                KeptForEachSubresource::of_each(
                    each_written.iter().copied().map(entering).collect(),
                )
            }
        })
    }

    /// Add to `batch` the barriers `scope`, an access of what is `reached` of
    /// the resource at `place` among `graph`'s, needs, and leave it as the
    /// access does.
    pub(super) fn access(
        &mut self,
        graph: &RenderGraphOfOneCompile,
        place: usize,
        reached: Reached,
        scope: &AccessScope,
        batch: &mut BarrierBatchBeingPlanned,
    ) {
        let resource = &graph.resources[place];
        self.0.change_over(resource, reached, |reached, kept| {
            if let Some(barrier) = kept.accessed_by(scope) {
                add_to_the_batch(batch, (place, resource), reached, &barrier);
            }
        });
    }

    /// Leave what is `reached` of `resource` as an access needing `scope`
    /// does behind no barrier.
    pub(super) fn access_behind_no_barrier(
        &mut self,
        resource: &GraphResource,
        reached: Reached,
        scope: &AccessScope,
    ) {
        self.0.change_over(resource, reached, |_, kept| {
            kept.written |= scope.writes_anything();
            kept.state.after(scope, None);
        });
    }

    pub(super) fn needs_a_barrier_before(
        &self,
        resource: &GraphResource,
        reached: Reached,
        scope: &AccessScope,
    ) -> bool {
        self.0
            .over(resource, reached)
            .iter()
            .any(|kept| kept.state.barrier_before(scope).is_some())
    }

    pub(super) fn leave_one_subresource_in(
        &mut self,
        resource: &GraphResource,
        subresource: (u32, u32),
        state: SubresourceState,
    ) {
        self.0
            .change_over(resource, Reached::OneSubresource(subresource), |_, kept| {
                kept.state = state;
            });
    }

    /// Whether anything wrote the `(layer, level)` `subresource` of `resource`.
    pub(super) fn was_written_at(&self, resource: &GraphResource, subresource: (u32, u32)) -> bool {
        self.0
            .over(resource, Reached::OneSubresource(subresource))
            .iter()
            .any(|kept| kept.written)
    }

    /// Which subresources anything wrote, for the next graph that names the
    /// resource: told apart only where a state standing for them all would
    /// say that one nothing wrote was written.
    pub(super) fn subresources_written(&self, resource: &GraphResource) -> SubresourcesWritten {
        let subresource_count = resource.subresource_count();
        let each_written: Vec<bool> = match &self.0 {
            _ if subresource_count == 1 => return SubresourcesWritten::AsTheirStateSays,
            KeptForEachSubresource::AlikeThroughout(alike)
                if alike.written != alike.state.was_never_written() =>
            {
                return SubresourcesWritten::AsTheirStateSays;
            }
            KeptForEachSubresource::AlikeThroughout(alike) => {
                vec![alike.written; subresource_count]
            }
            KeptForEachSubresource::ToldApart(each) => {
                each.iter().map(|kept| kept.written).collect()
            }
        };
        if each_written.iter().all(|written| *written) {
            return SubresourcesWritten::AsTheirStateSays;
        }
        SubresourcesWritten::Each(each_written.into())
    }

    /// Whether it entered as nothing had written it, and nothing has touched
    /// it since.
    pub(super) fn is_as_never_touched(&self) -> bool {
        self.0
            .each()
            .iter()
            .all(|kept| kept.state == SubresourceState::never_written())
    }

    pub(super) fn is_in_more_than_one_layout(&self) -> bool {
        let each = self.0.each();
        each.iter()
            .any(|kept| kept.state.layout != each[0].state.layout)
    }

    pub(super) fn standing_for_every_subresource(&self) -> SubresourceState {
        SubresourceState::standing_for_every_one_of(self.0.each().iter().map(|kept| kept.state))
    }
}

/// Add `barrier`, over what `reached` says of `resource`, which is at `place`
/// among the graph's, to `batch`.
fn add_to_the_batch(
    batch: &mut BarrierBatchBeingPlanned,
    (place, resource): (usize, &GraphResource),
    reached: Reached,
    barrier: &BarrierNeeded,
) {
    match (resource.is_an_image(), barrier.layouts) {
        (true, Some(layouts)) => {
            let transition = OneTransition {
                image: place,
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
        (true, None) => debug_assert!(
            false,
            "a barrier over the image at {place} with no layout, refused before any is planned"
        ),
        (false, _) => batch.add_buffer(place, barrier),
    }
}
