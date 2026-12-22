// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a write or a read outside a pass list leaves a registered texture in,
//! for the next access of it to wait on.

use streamlib_consumer_rhi::VulkanLayout;

use crate::core::context::gpu_context::render_graph_compile::{
    SubresourceState, where_a_later_reader_reads_an_image_in,
};
use crate::vulkan::rhi::{StagesAndAccesses, VulkanAccess, VulkanStage};

/// The layout an access left every level and layer of a texture in, with the
/// stages and accesses that made it: what the next access's barrier waits on
/// and nothing more. A writer names the scope it wrote in, so no reader has
/// to wait on every earlier command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureAccessLeft {
    state: SubresourceState,
}

impl TextureAccessLeft {
    /// A texture nothing has written, which holds no pixels.
    pub const fn never_written() -> Self {
        Self {
            state: SubresourceState::never_written(),
        }
    }

    /// Written in `layout` by `accesses` in `stages`, with no barrier after
    /// it: the next access waits on them.
    pub fn written_in(layout: VulkanLayout, stages: VulkanStage, accesses: VulkanAccess) -> Self {
        Self {
            state: SubresourceState::written_in(layout, StagesAndAccesses::of(stages, accesses)),
        }
    }

    /// Moved to `layout` by a barrier whose destination is `accesses` in
    /// `stages`, and read there: a later write waits on the read, and a read
    /// in another stage on the barrier.
    pub fn read_in(layout: VulkanLayout, stages: VulkanStage, accesses: VulkanAccess) -> Self {
        let read = StagesAndAccesses::of(stages, accesses);
        Self {
            state: SubresourceState {
                reads: read,
                ..SubresourceState::visible_to(layout, read)
            },
        }
    }

    /// Left in `layout` behind a barrier whose destination is every later
    /// command's reads, or by a submission that completed before another
    /// process handed the texture over: a later read in that layout needs no
    /// barrier. A reader the registration is never told of may be reading it,
    /// so a later write waits where such a reader reads. `UNDEFINED` holds no
    /// pixels, so it names a texture nothing has written.
    pub fn visible_to_every_later_command(layout: VulkanLayout) -> Self {
        if layout == VulkanLayout::UNDEFINED {
            return Self::never_written();
        }
        Self {
            state: SubresourceState {
                reads: where_a_later_reader_reads_an_image_in(layout),
                ..SubresourceState::visible_to_every_later_command(layout)
            },
        }
    }

    /// The layout the texture was left in.
    pub fn layout(&self) -> VulkanLayout {
        self.state.layout
    }

    pub(crate) const fn state(&self) -> SubresourceState {
        self.state
    }
}

impl From<SubresourceState> for TextureAccessLeft {
    fn from(state: SubresourceState) -> Self {
        Self { state }
    }
}
