// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one recorder every lowered pass is recorded by: each pass of a list
//! planned, behind the barriers its plan holds for it.

#[cfg(all(test, target_os = "linux"))]
mod an_image_moved_since_it_was_planned_for_tests;

use super::*;

use super::pass_list_planned::PlannedPassList;
use super::pass_lowering::{
    LoweredClear, LoweredComputePass, LoweredMipChainFill, LoweredPass, LoweredPassNamed,
    LoweredRasterPass, LoweredTarget,
};
use super::render_graph_compile::AttachmentStart;
use crate::core::context::surfaces_and_their_stores::surface_to_surface_copy::ResolvedSurfaceCopy;
use crate::vulkan::rhi::{
    AttachmentStore, BarrierBatch, OffscreenAttachmentStart, OffscreenColorTarget,
    OffscreenDepthTarget, OffscreenPassOfARecording, RhiCommandRecorder, WhatAPassWasGiven,
};

impl PlannedPassList {
    /// Record `passes`, the list planned, in the order its compile runs them,
    /// each through its slot of `slots`, a slot of its kernel's descriptor
    /// ring, `None` for one that runs none: before each the barriers the
    /// compile planned, and after the last the barriers that close the graph.
    /// Whatever a pass refuses is refused by its name.
    ///
    /// Answers the place among the passes timed on their own of the one each
    /// GPU timestamp mark follows, in the order the marks are recorded.
    pub(super) fn record(
        &self,
        recorder: &mut RhiCommandRecorder,
        passes: &[LoweredPassNamed],
        slots: &[Option<u32>],
    ) -> Result<Vec<usize>> {
        let mut timed_before = 0;
        let passes_of_the_graph: Vec<PassToRecord<'_>> = passes
            .iter()
            .zip(slots)
            .map(|(named, slot)| {
                let place_among_the_timed = timed_before;
                timed_before += usize::from(named.pass.is_timed_on_its_own());
                PassToRecord {
                    named,
                    slot: *slot,
                    place_among_the_timed,
                }
            })
            .collect();
        let mut timed_in_the_order_marked = Vec::with_capacity(timed_before);
        let compiled = &self.compiled;
        let handle_of = |place: &usize| self.graph.graph.resources[*place].key.handle();
        let mut barriers = BarrierBatch::default();
        let mut scopes = compiled.rendering_scopes.iter().peekable();
        let mut place = 0;
        while place < compiled.order.len() {
            compiled.barriers_before[place].rename_into(&mut barriers, handle_of);
            match scopes.next_if(|scope| scope.passes.start == place) {
                Some(scope) => {
                    let passes = compiled.order[scope.passes.clone()]
                        .iter()
                        .map(|pass| passes_of_the_graph[*pass]);
                    let starts = &compiled.attachment_starts[scope.passes.clone()];
                    record_one_rendering_scope(
                        recorder,
                        passes.clone().zip(starts),
                        &scope.stores,
                        &barriers,
                    )?;
                    timed_in_the_order_marked.extend(passes.map(|pass| pass.place_among_the_timed));
                    place = scope.passes.end;
                }
                None => {
                    let pass = passes_of_the_graph[compiled.order[place]];
                    let is_timed_on_its_own = pass.named.pass.is_timed_on_its_own();
                    let counted = is_timed_on_its_own
                        .then(|| {
                            recorder
                                .host_inner_mut()
                                .begin_counting_a_pass(|| what_the_pass_was_given(&pass.named.pass))
                        })
                        .flatten();
                    let recorded = record_one_pass(recorder, pass, &barriers);
                    recorder.host_inner_mut().end_counting_a_pass(counted);
                    recorded.map_err(|refusal| pass.named.refusal_in_this_pass(refusal))?;
                    if is_timed_on_its_own {
                        recorder.record_a_gpu_timestamp_mark();
                        timed_in_the_order_marked.push(pass.place_among_the_timed);
                    }
                    place += 1;
                }
            }
        }
        compiled
            .closing_barriers
            .rename_into(&mut barriers, handle_of);
        recorder.host_inner_mut().record_barrier_batch(&barriers)?;
        Ok(timed_in_the_order_marked)
    }
}

/// A lowered pass to record.
#[derive(Clone, Copy)]
struct PassToRecord<'list> {
    named: &'list LoweredPassNamed,
    /// The slot of its kernel's descriptor ring it records through, where it
    /// runs one.
    slot: Option<u32>,
    /// How many passes the list holds before it that are timed on their own:
    /// its own place among them, where it is.
    place_among_the_timed: usize,
}

impl PassToRecord<'_> {
    /// The slot it records through; refused where it was given none.
    fn slot_of_its_kernels_ring(&self) -> Result<u32> {
        self.slot.ok_or_else(|| {
            Error::GpuError("the pass was given no slot of its kernel's descriptor ring".into())
        })
    }
}

/// What `pass`, which draws nothing, was given, as a recording that counts its work says.
fn what_the_pass_was_given(pass: &LoweredPass) -> WhatAPassWasGiven {
    match pass {
        LoweredPass::Compute(compute) => {
            let mut structures = compute.structures_it_may_trace_through();
            WhatAPassWasGiven::Computes {
                workgroups: compute
                    .group_count
                    .iter()
                    .map(|count| u64::from(*count))
                    .fold(1, u64::saturating_mul),
                traces_through: structures
                    .next()
                    .filter(|_| structures.next().is_none())
                    .map(|structure| structure.host_inner().as_traced_through()),
            }
        }
        LoweredPass::Raster(_)
        | LoweredPass::Copy(_)
        | LoweredPass::MipChainFill(_)
        | LoweredPass::Clear(_)
        | LoweredPass::MeshesBuiltAgain(_) => WhatAPassWasGiven::NothingCounted,
    }
}

/// Record `pass`, which draws nothing, behind `barriers`. Whatever it refuses
/// is refused before its barriers are recorded: a barrier into a layout its
/// image's usage does not take is itself invalid.
fn record_one_pass(
    recorder: &mut RhiCommandRecorder,
    pass: PassToRecord<'_>,
    barriers: &BarrierBatch,
) -> Result<()> {
    match &pass.named.pass {
        LoweredPass::Copy(copy) => record_one_copy(recorder, copy, barriers),
        LoweredPass::MipChainFill(fill) => record_one_mip_chain_fill(recorder, fill, barriers),
        LoweredPass::Clear(clear) => record_one_clear(recorder, clear, barriers),
        LoweredPass::Compute(compute) => record_one_compute_pass(
            recorder,
            compute,
            pass.slot_of_its_kernels_ring()?,
            barriers,
        ),
        LoweredPass::MeshesBuiltAgain(meshes) => {
            recorder.host_inner_mut().record_barrier_batch(barriers)?;
            meshes.record(recorder)
        }
        LoweredPass::Raster(_) => Err(Error::GpuError(
            "a draw records in a rendering scope".into(),
        )),
    }
}

/// Record `passes`, each a draw into the same targets with how it starts
/// them, in one rendering scope behind `barriers`, the targets starting as the
/// first draw starts them and stored as `stores` says. Every pass is checked
/// before the scope opens, a refusal naming the one it came from.
fn record_one_rendering_scope<'list>(
    recorder: &mut RhiCommandRecorder,
    passes: impl Iterator<Item = (PassToRecord<'list>, &'list Vec<AttachmentStart>)>,
    stores: &[AttachmentStore],
    barriers: &BarrierBatch,
) -> Result<()> {
    let checked = passes
        .map(|(pass, starts)| {
            check_one_draw(recorder, pass, starts)
                .map_err(|refusal| pass.named.refusal_in_this_pass(refusal))
        })
        .collect::<Result<Vec<_>>>()?;
    recorder.record_a_rendering_scope(&checked, stores, barriers)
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

/// Check the draw of `pass`, its color targets and then its depth target
/// starting as `starts` says.
fn check_one_draw<'list>(
    recorder: &mut RhiCommandRecorder,
    pass: PassToRecord<'list>,
    starts: &[AttachmentStart],
) -> Result<OffscreenPassOfARecording<'list>> {
    let LoweredPass::Raster(raster) = &pass.named.pass else {
        return Err(Error::GpuError(
            "a rendering scope holds draws alone, and the pass is none".into(),
        ));
    };
    let raster: &LoweredRasterPass = raster;
    let slot = pass.slot_of_its_kernels_ring()?;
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
    recorder.check_an_offscreen_graphics_pass(
        &raster.draw_bindings,
        slot,
        &color_targets,
        depth_target,
        raster.extent,
        raster.draw,
    )
}

/// How `target`, already in `attachment_layout` behind its pass's barriers,
/// starts, as the graph found `start` for it.
fn how_the_target_starts<V: Copy>(
    target: &LoweredTarget<V>,
    start: AttachmentStart,
    attachment_layout: VulkanLayout,
) -> OffscreenAttachmentStart<V> {
    match start {
        AttachmentStart::Loaded => OffscreenAttachmentStart::Keep {
            layout_now: attachment_layout,
        },
        // Its barrier has moved it already, and kept every texel the draw
        // leaves alone.
        AttachmentStart::NotCaredFor => OffscreenAttachmentStart::DontCare {
            layout_now: attachment_layout,
        },
        AttachmentStart::ClearedToItsValue | AttachmentStart::ClearedAsNeverWritten => {
            OffscreenAttachmentStart::ClearLevelTo {
                value: target.cleared_to,
                layout_now: attachment_layout,
            }
        }
    }
}
