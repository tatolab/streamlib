// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one recorder every lowered pass is recorded by: a list's render graph
//! compiled, then each pass recorded behind the barriers planned for it.

#[cfg(all(test, target_os = "linux"))]
mod an_image_moved_since_it_was_planned_for_tests;

use super::*;

use super::pass_lowering::{
    LoweredClear, LoweredComputePass, LoweredMipChainFill, LoweredPass, LoweredPassNamed,
    LoweredRasterPass, LoweredTarget, LoweredTargetStart,
};
use super::render_graph_compile::{
    AttachmentStart, CompiledRenderGraph, RenderGraphRefused, compile_the_render_graph,
};
use super::render_graph_of_the_lowered_passes::{
    RenderGraphOfAPassList, StatesTheListsBeforeLeave,
};
use crate::core::context::surfaces_and_their_stores::surface_to_surface_copy::ResolvedSurfaceCopy;
use crate::vulkan::rhi::{
    BarrierBatch, OffscreenAttachmentStart, OffscreenColorTarget, OffscreenDepthTarget,
    RhiCommandRecorder,
};

/// A pass list as it was recorded: its render graph, with the state it found
/// each image in, and what the graph compiled to, which the recording holds.
pub(super) struct RecordedPassList {
    graph: RenderGraphOfAPassList,
    compiled: CompiledRenderGraph,
}

impl RecordedPassList {
    /// Compile `passes` and record them into `recorder`, each raster and
    /// compute pass through the slot of its kernel's descriptor ring at its
    /// index in `slots`, with a GPU timestamp mark after every pass timed on
    /// its own, so each such pass's GPU time is its own and a clear's is
    /// counted in the pass after it. Each image is found in the state
    /// `states_the_lists_before_leave` holds for it, that the lists ahead of
    /// this one in the same submission leave it in, else as its registration
    /// reads now. A refusal names the pass it came from.
    pub(super) fn record(
        recorder: &mut RhiCommandRecorder,
        passes: &[LoweredPassNamed],
        slots: &[Option<u32>],
        states_the_lists_before_leave: &StatesTheListsBeforeLeave,
    ) -> Result<Self> {
        let graph =
            RenderGraphOfAPassList::of_the_lowered_passes(passes, states_the_lists_before_leave)?;
        // The exports a list leaves for its readers close its graph and are
        // no pass of it.
        let passes_of_the_graph: Vec<(&LoweredPassNamed, Option<u32>)> = passes
            .iter()
            .zip(slots)
            .filter(|(named, _)| named.pass.kind_to_the_graph().is_some())
            .map(|(named, slot)| (named, *slot))
            .collect();
        let compiled = compile_the_render_graph(&graph.graph).map_err(
            |RenderGraphRefused { pass, why }| {
                passes_of_the_graph[pass]
                    .0
                    .refusal_in_this_pass(Error::GpuError(why))
            },
        )?;
        for ((pass, barriers), starts) in compiled
            .order
            .iter()
            .zip(&compiled.barriers_before)
            .zip(&compiled.attachment_starts)
        {
            let (named, slot) = passes_of_the_graph[*pass];
            record_one_pass(recorder, &named.pass, slot, barriers, starts)
                .map_err(|refusal| named.refusal_in_this_pass(refusal))?;
            if named.pass.is_timed_on_its_own() {
                recorder.record_a_gpu_timestamp_mark();
            }
        }
        recorder
            .host_inner_mut()
            .record_barrier_batch(&compiled.closing_barriers)?;
        Ok(Self { graph, compiled })
    }

    /// Whether the recording still holds with each image in the state it is
    /// in now, read as [`Self::record`] reads it: whether the graph compiles
    /// from those states to the very barriers and target starts recorded.
    /// Where it does, the states it leaves are taken from that compile.
    pub(super) fn still_holds_after(
        &mut self,
        states_the_lists_before_leave: &StatesTheListsBeforeLeave,
    ) -> bool {
        if !self
            .graph
            .read_the_state_each_image_enters_in(states_the_lists_before_leave)
        {
            return true;
        }
        // A graph refused from the states it finds now is refused by name
        // where it is recorded again.
        let Ok(compiled_now) = compile_the_render_graph(&self.graph.graph) else {
            return false;
        };
        let records_the_same = compiled_now.records_what(&self.compiled);
        if records_the_same {
            self.compiled = compiled_now;
        }
        records_the_same
    }

    /// Note in `states_left` the state the list leaves each of its images in.
    pub(super) fn note_the_states_it_leaves(&self, states_left: &mut StatesTheListsBeforeLeave) {
        states_left.extend(
            self.graph
                .images_with_their_registrations()
                .map(|(place, key, _)| (key, self.compiled.states_left[place])),
        );
    }

    /// Publish the state the list leaves each of its images in on every
    /// registration naming it.
    pub(super) fn publish_the_states_it_leaves(&self) {
        for (place, _, registrations) in self.graph.images_with_their_registrations() {
            for registration in registrations {
                registration.note_the_access_left(self.compiled.states_left[place].into());
            }
        }
    }
}

/// Record `pass` behind `barriers`, through `slot` of its kernel's
/// descriptor ring where it runs one, its targets starting as `starts` says.
/// Whatever the pass refuses is refused before its barriers are recorded: a
/// barrier into a layout its image's usage does not take is itself invalid.
fn record_one_pass(
    recorder: &mut RhiCommandRecorder,
    pass: &LoweredPass,
    slot: Option<u32>,
    barriers: &BarrierBatch,
    starts: &[AttachmentStart],
) -> Result<()> {
    match (pass, slot) {
        (LoweredPass::Copy(copy), _) => record_one_copy(recorder, copy, barriers),
        (LoweredPass::MipChainFill(fill), _) => record_one_mip_chain_fill(recorder, fill, barriers),
        (LoweredPass::Clear(clear), _) => record_one_clear(recorder, clear, barriers),
        // Never recorded as a pass: the graph's closing barrier does its work.
        (LoweredPass::ExportsLeftForTheirReaders(_), _) => Ok(()),
        (LoweredPass::Compute(compute), Some(set)) => {
            record_one_compute_pass(recorder, compute, set, barriers)
        }
        (LoweredPass::Raster(raster), Some(slot)) => {
            record_one_raster_pass(recorder, raster, slot, barriers, starts)
        }
        (LoweredPass::Raster(_) | LoweredPass::Compute(_), None) => Err(Error::GpuError(
            "the pass was given no slot of its kernel's descriptor ring".into(),
        )),
    }
}

/// Record `compute`'s dispatch behind `barriers`, through its kernel's batch
/// descriptor set `set`.
fn record_one_compute_pass(
    recorder: &mut RhiCommandRecorder,
    compute: &LoweredComputePass,
    set: u32,
    barriers: &BarrierBatch,
) -> Result<()> {
    let mut staged = compute.kernel.begin_dispatch();
    for bound in &compute.bindings {
        bound.dispatch_binding.stage_into(&mut staged)?;
    }
    // A kernel that declares push constants must be given them even when
    // the payload is empty, so the size mismatch is refused rather than
    // the dispatch running without them.
    if compute.kernel.push_constant_size() > 0 || !compute.push_constants.is_empty() {
        staged.set_push_constants(&compute.push_constants)?;
    }
    recorder.host_inner_mut().record_barrier_batch(barriers)?;
    let [group_count_x, group_count_y, group_count_z] = compute.group_count;
    recorder.record_staged_dispatch(
        staged,
        set as usize,
        group_count_x,
        group_count_y,
        group_count_z,
    )
}

/// Record `fill` behind `barriers`: every level of its texture below level 0
/// filled from level 0, each a linear-filtered blit of the one before.
fn record_one_mip_chain_fill(
    recorder: &mut RhiCommandRecorder,
    fill: &LoweredMipChainFill,
    barriers: &BarrierBatch,
) -> Result<()> {
    recorder
        .host_inner_mut()
        .record_mip_chain_fill_behind_its_barriers(fill.registration.texture(), barriers)
}

/// Record `clear` behind `barriers`: every level and layer of its texture
/// cleared to its value.
fn record_one_clear(
    recorder: &mut RhiCommandRecorder,
    clear: &LoweredClear,
    barriers: &BarrierBatch,
) -> Result<()> {
    recorder
        .host_inner_mut()
        .record_clear_of_a_whole_texture_behind_its_barriers(
            clear.registration.texture(),
            clear.value,
            barriers,
        )
}

/// Record `copy` behind `barriers`.
fn record_one_copy(
    recorder: &mut RhiCommandRecorder,
    copy: &ResolvedSurfaceCopy,
    barriers: &BarrierBatch,
) -> Result<()> {
    copy.refuse_what_no_recorder_copies(recorder)?;
    recorder.host_inner_mut().record_barrier_batch(barriers)?;
    copy.record_in_the_transfer_layouts(recorder)
}

/// Record `raster`'s draw behind `barriers`, through `slot`, its color
/// targets and then its depth target starting as `starts` says.
fn record_one_raster_pass(
    recorder: &mut RhiCommandRecorder,
    raster: &LoweredRasterPass,
    slot: u32,
    barriers: &BarrierBatch,
    starts: &[AttachmentStart],
) -> Result<()> {
    let target_count = raster.color_targets.len() + usize::from(raster.depth_target.is_some());
    if starts.len() != target_count {
        return Err(Error::GpuError(format!(
            "the pass draws into {target_count} targets, and its graph starts {}",
            starts.len()
        )));
    }
    let color_targets: Vec<OffscreenColorTarget<'_>> = raster
        .color_targets
        .iter()
        .zip(starts)
        .map(|(target, start)| OffscreenColorTarget {
            texture: target.registration.texture(),
            mip_level: target.mip_level,
            array_layer: target.array_layer,
            start: how_the_target_starts(target, *start, VulkanLayout::COLOR_ATTACHMENT_OPTIMAL),
        })
        .collect();
    let depth_target = raster
        .depth_target
        .as_ref()
        .zip(starts.get(raster.color_targets.len()))
        .map(|(target, start)| OffscreenDepthTarget {
            texture: target.registration.texture(),
            start: how_the_target_starts(
                target,
                *start,
                VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL,
            ),
        });
    recorder.record_offscreen_graphics_pass(
        &raster.draw_bindings,
        slot,
        &color_targets,
        depth_target,
        raster.extent,
        raster.draw,
        barriers,
    )
}

/// How `target`, already in `attachment_layout` behind its pass's barriers,
/// starts, as the graph found `start` for it.
fn how_the_target_starts<V: Copy>(
    target: &LoweredTarget<V>,
    start: AttachmentStart,
    attachment_layout: VulkanLayout,
) -> OffscreenAttachmentStart<V> {
    let (LoweredTargetStart::ClearTo(value)
    | LoweredTargetStart::Keep {
        where_never_written: value,
    }) = target.start;
    match start {
        AttachmentStart::Loaded => OffscreenAttachmentStart::Keep {
            layout_now: attachment_layout,
        },
        // Its barrier has moved it already, and kept every texel the draw
        // leaves alone.
        AttachmentStart::ClearedToItsValue | AttachmentStart::ClearedAsNeverWritten => {
            OffscreenAttachmentStart::ClearLevelTo {
                value,
                layout_now: attachment_layout,
            }
        }
    }
}
