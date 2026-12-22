// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the work so far left one subresource in, and the barrier an access
//! needs before it.

use std::sync::Arc;

use streamlib_consumer_rhi::VulkanLayout;

use super::scope_of_an_access::AccessScope;
use crate::vulkan::rhi::{StagesAndAccesses, VulkanAccess};

/// The latest write to a subresource a later access may have to wait for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum LastWrite {
    /// Nothing the GPU must wait for: never written, or written by the host
    /// before the submission, which submitting makes visible.
    Nothing,
    /// Written in these stages with these accesses. An access with no
    /// accesses names a write already made available, which a later barrier
    /// only chains from: what a barrier, a layout transition included, left.
    In(StagesAndAccesses),
    /// Written before a barrier that every later command waits on and sees
    /// the write through: what a write outside the graph closes with.
    VisibleToEveryLaterCommand,
}

/// What the work so far left one subresource in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SubresourceState {
    /// `UNDEFINED` for a buffer, which has none.
    pub(crate) layout: VulkanLayout,
    pub(crate) last_write: LastWrite,
    /// The stages and accesses the last write has been made visible to.
    pub(crate) visible_to: StagesAndAccesses,
    /// Every read since the last write, which a later write or layout
    /// transition waits for.
    pub(crate) reads: StagesAndAccesses,
}

/// Which of a resource's subresources anything has written. A read moves a
/// layout and writes nothing, so no state says it once one stands for them all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum SubresourcesWritten {
    /// Every one of them, or none where the state they are in is that of
    /// one nothing wrote.
    #[default]
    AsTheirStateSays,
    /// Whether each was, by [`super::GraphResource::subresource_index`].
    Each(Arc<[bool]>),
}

impl SubresourcesWritten {
    /// Which of a resource's `subresource_count` subresources anything wrote
    /// once a copy touched its first, and `wrote` it or only read it; none was
    /// before where `none_was_before` and no list says otherwise.
    pub(crate) fn once_the_first_is(
        &self,
        wrote: bool,
        subresource_count: usize,
        none_was_before: bool,
    ) -> Self {
        let mut each_written: Vec<bool> = match self {
            Self::AsTheirStateSays if !none_was_before => return Self::AsTheirStateSays,
            Self::AsTheirStateSays => vec![false; subresource_count],
            Self::Each(each_written) => each_written.to_vec(),
        };
        if let Some(first) = each_written.first_mut() {
            *first |= wrote;
        }
        Self::of_each(each_written)
    }

    /// Whether each was, told apart only where some was not: the state of one
    /// touched otherwise says it was written.
    pub(super) fn of_each(each_written: Vec<bool>) -> Self {
        if each_written.iter().all(|written| *written) {
            Self::AsTheirStateSays
        } else {
            Self::Each(each_written.into())
        }
    }
}

/// The barrier one subresource needs before an access: wait for `src`, make
/// it visible to `dst`, and move it from `old_layout` to `new_layout`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BarrierNeeded {
    pub(crate) src: StagesAndAccesses,
    pub(crate) dst: StagesAndAccesses,
    /// The layout an image's barrier moves it from and to, the one it is in
    /// twice where it moves it nowhere; `None` for a buffer.
    pub(crate) layouts: Option<(VulkanLayout, VulkanLayout)>,
}

impl BarrierNeeded {
    /// The layouts the barrier moves an image between, where it moves it.
    pub(crate) fn moves_the_layout(&self) -> Option<(VulkanLayout, VulkanLayout)> {
        self.layouts
            .filter(|(old_layout, new_layout)| old_layout != new_layout)
    }
}

impl SubresourceState {
    /// A subresource nothing has written.
    pub(crate) const fn never_written() -> Self {
        Self {
            layout: VulkanLayout::UNDEFINED,
            last_write: LastWrite::Nothing,
            visible_to: StagesAndAccesses::NOTHING,
            reads: StagesAndAccesses::NOTHING,
        }
    }

    /// Whether the last access was a read behind a barrier, which wrote
    /// nothing: [`Self::visible_to`] with the read noted.
    pub(crate) fn is_left_by_a_read(&self) -> bool {
        !self.reads.is_nothing()
            && matches!(self.last_write, LastWrite::In(written) if written.accesses == VulkanAccess::NONE)
    }

    /// A subresource in `layout` that `written` wrote, made visible to nothing yet.
    pub(crate) const fn written_in(layout: VulkanLayout, written: StagesAndAccesses) -> Self {
        Self {
            layout,
            last_write: LastWrite::In(written),
            visible_to: StagesAndAccesses::NOTHING,
            reads: StagesAndAccesses::NOTHING,
        }
    }

    /// A subresource in `layout` whose last write a barrier made visible to
    /// `readers`.
    pub(crate) const fn visible_to(layout: VulkanLayout, readers: StagesAndAccesses) -> Self {
        Self {
            layout,
            last_write: LastWrite::In(StagesAndAccesses::of(readers.stages, VulkanAccess::NONE)),
            visible_to: readers,
            reads: StagesAndAccesses::NOTHING,
        }
    }

    /// A subresource in `layout` that a write outside the graph left visible
    /// to every later command.
    pub(crate) const fn visible_to_every_later_command(layout: VulkanLayout) -> Self {
        Self {
            layout,
            last_write: LastWrite::VisibleToEveryLaterCommand,
            visible_to: StagesAndAccesses::NOTHING,
            reads: StagesAndAccesses::NOTHING,
        }
    }

    /// A subresource in `layout` that may have been written by another device
    /// or the host, in no command of this queue: nothing here can be waited
    /// on, and the first access takes a barrier making the write visible.
    pub(crate) const fn written_outside_every_queue(layout: VulkanLayout) -> Self {
        Self::written_in(layout, StagesAndAccesses::NOTHING)
    }

    /// Whether nothing has written the subresource.
    pub(crate) fn was_never_written(&self) -> bool {
        self.layout == VulkanLayout::UNDEFINED && self.last_write == LastWrite::Nothing
    }

    /// The source scope a barrier waiting on the last write names, for a
    /// barrier whose destination is `dst`: a write every later command
    /// already waits on is chained from through `dst`'s own stages.
    fn waiting_on_the_last_write(&self, dst: StagesAndAccesses) -> StagesAndAccesses {
        match self.last_write {
            LastWrite::Nothing => StagesAndAccesses::NOTHING,
            LastWrite::In(written) => written,
            LastWrite::VisibleToEveryLaterCommand => {
                StagesAndAccesses::of(dst.stages, VulkanAccess::NONE)
            }
        }
    }

    /// The barrier `access` needs before it, or `None` where the subresource
    /// is already in its layout, its last write visible where it waits and
    /// no read it would overwrite is left unordered.
    pub(crate) fn barrier_before(&self, access: &AccessScope) -> Option<BarrierNeeded> {
        let dst = access.waits_in;
        let transitions = access.layout.is_some_and(|layout| layout != self.layout);
        let waits_on_the_write = match self.last_write {
            LastWrite::Nothing | LastWrite::VisibleToEveryLaterCommand => false,
            LastWrite::In(_) => !self.visible_to.covers(dst),
        };
        let overwrites_unordered_reads = access.writes_anything() && !self.reads.is_nothing();
        if !transitions && !waits_on_the_write && !overwrites_unordered_reads {
            return None;
        }
        let mut src = StagesAndAccesses::NOTHING;
        if transitions || waits_on_the_write || access.writes_anything() {
            src = src.and(self.waiting_on_the_last_write(dst));
        }
        if transitions || overwrites_unordered_reads {
            src = src.and(StagesAndAccesses::of(self.reads.stages, VulkanAccess::NONE));
        }
        let layouts = access.layout.map(|new_layout| match transitions {
            true if access.discards => (VulkanLayout::UNDEFINED, new_layout),
            true => (self.layout, new_layout),
            false => (self.layout, self.layout),
        });
        Some(BarrierNeeded { src, dst, layouts })
    }

    /// The state after `barrier`, where one was recorded, and then `access`.
    pub(crate) fn after(&mut self, access: &AccessScope, barrier: Option<&BarrierNeeded>) {
        if let Some(barrier) = barrier {
            if let Some((_, new_layout)) = barrier.moves_the_layout() {
                *self = Self::visible_to(new_layout, barrier.dst);
            } else {
                self.visible_to = self.visible_to.and(barrier.dst);
                if barrier.src.stages.0 & self.reads.stages.0 == self.reads.stages.0 {
                    self.reads = StagesAndAccesses::NOTHING;
                }
            }
        }
        if access.writes_anything() {
            self.last_write = LastWrite::In(access.writes);
            self.visible_to = StagesAndAccesses::NOTHING;
            self.reads = StagesAndAccesses::NOTHING;
        } else {
            self.reads = self.reads.and(access.reads);
        }
    }

    /// One state standing for every one of `states`, as a registration
    /// holds one for its whole image: their one layout, every write and read
    /// any left, visible only where it is visible in all.
    pub(crate) fn standing_for_every_one_of(states: impl IntoIterator<Item = Self>) -> Self {
        let mut states = states.into_iter();
        let Some(first) = states.next() else {
            return Self::never_written();
        };
        states.fold(first, |merged, state| Self {
            layout: merged.layout,
            last_write: match (merged.last_write, state.last_write) {
                (LastWrite::In(first), LastWrite::In(second)) => LastWrite::In(first.and(second)),
                (LastWrite::In(written), _) | (_, LastWrite::In(written)) => LastWrite::In(written),
                (LastWrite::VisibleToEveryLaterCommand, _)
                | (_, LastWrite::VisibleToEveryLaterCommand) => {
                    LastWrite::VisibleToEveryLaterCommand
                }
                (LastWrite::Nothing, LastWrite::Nothing) => LastWrite::Nothing,
            },
            visible_to: merged.visible_to.in_common_with(state.visible_to),
            reads: merged.reads.and(state.reads),
        })
    }
}
