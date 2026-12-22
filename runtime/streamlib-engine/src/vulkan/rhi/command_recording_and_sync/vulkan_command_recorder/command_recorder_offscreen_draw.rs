// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One offscreen draw recorded on its own, behind barriers that wait on every
//! earlier command, for a caller that tracks no more than its targets' layouts.

use super::*;
use crate::vulkan::rhi::{
    AttachmentStore, BarrierBatch, OffscreenAttachmentStart, OffscreenColorTarget,
    OffscreenDepthTarget, OffscreenDraw, StagedGraphicsDrawBindings, StagesAndAccesses,
};

/// The descriptor-ring slot a draw recorded on its own goes through.
const SLOT_OF_A_DRAW_ON_ITS_OWN: u32 = 0;

/// Every earlier write, at every stage: a pool slot can be handed back while a
/// reader's submission is still in flight.
const EVERY_EARLIER_COMMAND: StagesAndAccesses =
    StagesAndAccesses::of(VulkanStage::ALL_COMMANDS, VulkanAccess::MEMORY_WRITE);

/// The barrier an attachment starting as `start` enters its pass behind, over
/// the whole of `texture`, so its levels and layers keep one layout.
fn entry_barrier<V>(
    texture: &Texture,
    start: &OffscreenAttachmentStart<V>,
    drawn_at: VulkanStage,
    read_and_written: (VulkanAccess, VulkanAccess),
    drawn_in: VulkanLayout,
) -> Option<crate::vulkan::rhi::ImageBarrierOfABatch> {
    let (read, written) = read_and_written;
    let accesses = match start {
        OffscreenAttachmentStart::Keep { .. } => read | written,
        OffscreenAttachmentStart::ClearTo(_)
        | OffscreenAttachmentStart::ClearLevelTo { .. }
        | OffscreenAttachmentStart::DontCare { .. } => written,
    };
    one_barrier_over_the_whole_of(
        texture,
        EVERY_EARLIER_COMMAND,
        StagesAndAccesses::of(drawn_at, accesses),
        (start.layout_it_enters_from(), drawn_in),
    )
}

impl RhiCommandRecorder {
    /// Record `draw`, its bindings staged on `draw_bindings`, over `extent` of
    /// `color_targets` and of the depth target the pipeline declares, through
    /// the first slot of its kernel's descriptor ring, which no submission
    /// still running may read, nor any other recording not yet submitted: a
    /// call writes the slot, a refused one too. A kernel this recording
    /// recorded already is refused, since the slot holds one draw's bindings at
    /// a time. The recorder keeps the kernel, and the caller each target, until
    /// the submission completes. Each
    /// target enters behind a barrier on every earlier command, is stored, and
    /// is left, every level of it, in `COLOR_ATTACHMENT_OPTIMAL` or
    /// `DEPTH_STENCIL_ATTACHMENT_OPTIMAL`, which the caller tracks. A refused
    /// draw records nothing and leaves `draw_bindings` as it was.
    pub fn record_an_offscreen_draw(
        &mut self,
        draw_bindings: &StagedGraphicsDrawBindings,
        color_targets: &[OffscreenColorTarget<'_>],
        depth_target: Option<OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
        draw: OffscreenDraw,
    ) -> Result<()> {
        self.host_inner()
            .refuse_a_graphics_kernel_already_recorded(draw_bindings.kernel())?;
        let color_barriers = color_targets.iter().filter_map(|target| {
            entry_barrier(
                target.texture,
                &target.start,
                VulkanStage::COLOR_ATTACHMENT_OUTPUT,
                (
                    VulkanAccess::COLOR_ATTACHMENT_READ,
                    VulkanAccess::COLOR_ATTACHMENT_WRITE,
                ),
                VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
            )
        });
        let depth_barrier = depth_target.as_ref().and_then(|target| {
            // The depth test reads what the pass itself cleared too.
            let tested = VulkanAccess::DEPTH_STENCIL_ATTACHMENT_READ
                | VulkanAccess::DEPTH_STENCIL_ATTACHMENT_WRITE;
            entry_barrier(
                target.texture,
                &target.start,
                VulkanStage::EARLY_FRAGMENT_TESTS | VulkanStage::LATE_FRAGMENT_TESTS,
                (tested, tested),
                VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
            )
        });
        let barriers = BarrierBatch {
            images: color_barriers.chain(depth_barrier).collect(),
            buffers: Vec::new(),
        };
        let stores = vec![
            AttachmentStore::Stored;
            color_targets.len() + usize::from(depth_target.is_some())
        ];
        let pass = self.check_an_offscreen_graphics_pass(
            draw_bindings,
            SLOT_OF_A_DRAW_ON_ITS_OWN,
            color_targets,
            depth_target,
            extent,
            draw,
        )?;
        self.record_a_rendering_scope(&[pass], &stores, &barriers)
    }
}
