// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The compile of one submission's passes, across the nodes that run them,
//! into the barriers recorded before each pass and as the graph closes, how
//! each target starts, and the state the graph leaves each resource in.
//!
//! Pure data: a resource is named by its key and its shape, a pass by the
//! accesses it makes, and nothing here holds a device, an image or a
//! command buffer. Every barrier comes from the one table in
//! [`scope_of_an_access`], from the stages and accesses the passes declare
//! and the state each resource enters the graph in; none waits on every
//! earlier command.

mod barrier_planning;
mod kind_of_a_declared_access;
#[cfg(test)]
mod pass_order;
mod scope_of_an_access;
mod subresource_states;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, btree_map::Entry};
use std::ops::Range;

use streamlib_consumer_rhi::VulkanLayout;

use barrier_planning::{BarrierBatchBeingPlanned, OneTransition};
pub(crate) use kind_of_a_declared_access::{kind_of_the_access, shader_stages_of};
#[cfg(test)]
pub(crate) use pass_order::{dependencies_between_the_passes, keeps_every_dependency};
use scope_of_an_access::AccessScope;
pub(crate) use scope_of_an_access::{
    GraphAccessKind, TargetLoad, scope_of, where_a_later_reader_reads_a_buffer,
    where_a_later_reader_reads_an_image_in,
};
pub(crate) use subresource_states::{BarrierNeeded, SubresourceState};

use crate::vulkan::rhi::{BarrierBatch, ImageAspect, StagesAndAccesses, VulkanAccess, VulkanStage};

/// One image or buffer the graph's passes name, by its raw Vulkan handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum GraphResourceKey {
    Image(u64),
    Buffer(u64),
}

/// What follows the graph that reads a resource it wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterTheGraph {
    /// Kept in the state the graph leaves it in; an image left in more than
    /// one layout across its subresources rests in one.
    KeptAsLeft,
    /// Read by later work, on this queue, in another process or by the
    /// host: an image is left in the layout it rests in for its readers, and
    /// an image's or a buffer's writes are made visible where they read it.
    LeftForLaterReaders,
}

/// One resource the graph's passes name.
#[derive(Clone, Debug)]
pub(crate) struct GraphResource {
    pub(crate) key: GraphResourceKey,
    /// The name a refusal calls it by.
    pub(crate) name: String,
    /// 1 for a buffer.
    pub(crate) mip_levels: u32,
    /// 1 for a buffer.
    pub(crate) array_layers: u32,
    pub(crate) aspect: ImageAspect,
    /// The state every subresource enters the graph in.
    pub(crate) entry: SubresourceState,
    /// The layout an image rests in for its readers.
    pub(crate) rests_in: VulkanLayout,
    pub(crate) after_the_graph: AfterTheGraph,
}

impl GraphResource {
    pub(crate) fn is_an_image(&self) -> bool {
        matches!(self.key, GraphResourceKey::Image(_))
    }

    fn subresource_count(&self) -> usize {
        (self.mip_levels * self.array_layers) as usize
    }

    fn subresource_index(&self, level: u32, layer: u32) -> usize {
        (layer * self.mip_levels + level) as usize
    }
}

/// One access a pass makes, over `levels` of `layers` of the resource at
/// `resource` among the graph's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GraphAccess {
    pub(crate) resource: usize,
    pub(crate) kind: GraphAccessKind,
    /// The shader stages a binding is read or written in; ignored for every
    /// other kind, whose stages are its own.
    pub(crate) shader_stages: VulkanStage,
    pub(crate) levels: Range<u32>,
    pub(crate) layers: Range<u32>,
    /// Whether the levels and layers it names hold texels the pass does not
    /// reach, which keep what they hold: a volume's other slices, or a
    /// target's past the extent the pass draws over.
    pub(crate) leaves_texels_alone: bool,
}

impl GraphAccess {
    /// What the access needs of each subresource of `resource` it names.
    pub(crate) fn scope_over(&self, resource: &GraphResource) -> AccessScope {
        let scope = scope_of(self.kind, self.shader_stages, resource.is_an_image());
        AccessScope {
            discards: scope.discards && !self.leaves_texels_alone,
            ..scope
        }
    }

    /// Each layer and level of `resource` the access names, layer by layer;
    /// the one there is for a buffer.
    pub(crate) fn subresources_of(
        &self,
        resource: &GraphResource,
    ) -> impl Iterator<Item = (u32, u32)> + use<> {
        let (levels, layers) = if resource.is_an_image() {
            (self.levels.clone(), self.layers.clone())
        } else {
            (0..1, 0..1)
        };
        layers.flat_map(move |layer| levels.clone().map(move |level| (layer, level)))
    }
}

/// What a pass of the graph runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GraphPassKind {
    Raster,
    Compute,
    Copy,
    /// Every level below level 0 filled from the one above it, each read as
    /// the source of the next once written.
    MipChainFill,
    Clear,
}

/// One pass of the graph.
#[derive(Clone, Debug)]
pub(crate) struct PassOfTheGraph {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "read only by the tests, whose golden lists name each pass; a refusal is \
                      named by the caller, from the pass's place"
        )
    )]
    pub(crate) name: String,
    pub(crate) kind: GraphPassKind,
    pub(crate) accesses: Vec<GraphAccess>,
}

/// Every resource and pass of one compile, the passes in node order and
/// each node's in the order it declared them.
#[derive(Clone, Debug, Default)]
pub(crate) struct RenderGraphOfOneCompile {
    pub(crate) resources: Vec<GraphResource>,
    pub(crate) passes: Vec<PassOfTheGraph>,
}

/// How a target starts its pass, in the order the pass names its targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AttachmentStart {
    /// Cleared to the value the pass declares.
    ClearedToItsValue,
    /// Cleared to the kernel's value for a target nothing has written.
    ClearedAsNeverWritten,
    /// Drawn over what it holds.
    Loaded,
}

/// The graph compiled.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CompiledRenderGraph {
    /// The passes, by their place among the graph's, in the order they run.
    pub(crate) order: Vec<usize>,
    /// The barriers before each pass, by its place in `order`.
    pub(crate) barriers_before: Vec<BarrierBatch>,
    pub(crate) closing_barriers: BarrierBatch,
    /// How each target of each pass starts, by its place in `order`.
    pub(crate) attachment_starts: Vec<Vec<AttachmentStart>>,
    /// The state each resource is left in, by its place among the graph's.
    pub(crate) states_left: Vec<SubresourceState>,
}

impl CompiledRenderGraph {
    /// Whether a recording of this is, command for command, one of `other`:
    /// the passes in one order, behind the same barriers, with their targets
    /// started alike.
    pub(crate) fn records_what(&self, other: &Self) -> bool {
        self.order == other.order
            && self.barriers_before == other.barriers_before
            && self.closing_barriers == other.closing_barriers
            && self.attachment_starts == other.attachment_starts
    }
}

/// Why the graph refused a pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RenderGraphRefused {
    /// The pass, by its place among the graph's.
    pub(crate) pass: usize,
    pub(crate) why: String,
}

/// Compile `graph` with its passes in the order it holds them.
pub(crate) fn compile_the_render_graph(
    graph: &RenderGraphOfOneCompile,
) -> Result<CompiledRenderGraph, RenderGraphRefused> {
    let order: Vec<usize> = (0..graph.passes.len()).collect();
    compile_the_render_graph_in_order(graph, &order)
}

/// Compile `graph` with its passes run in `order`, which names each once.
pub(crate) fn compile_the_render_graph_in_order(
    graph: &RenderGraphOfOneCompile,
    order: &[usize],
) -> Result<CompiledRenderGraph, RenderGraphRefused> {
    let mut states: Vec<Vec<SubresourceState>> = graph
        .resources
        .iter()
        .map(|resource| vec![resource.entry; resource.subresource_count()])
        .collect();
    // Kept beside the states: a read moves a layout and writes nothing.
    let mut written: Vec<Vec<bool>> = graph
        .resources
        .iter()
        .map(|resource| vec![!resource.entry.was_never_written(); resource.subresource_count()])
        .collect();
    let mut touched = vec![false; graph.resources.len()];
    let mut barriers_before = Vec::with_capacity(order.len());
    let mut attachment_starts = Vec::with_capacity(order.len());
    for &pass_index in order {
        let pass = &graph.passes[pass_index];
        let refused = |why: String| RenderGraphRefused {
            pass: pass_index,
            why,
        };
        refuse_what_nothing_wrote(graph, pass, &written).map_err(refused)?;
        attachment_starts.push(how_each_target_starts(graph, pass, &written));
        let needs = what_each_subresource_needs(graph, pass).map_err(refused)?;
        let mut batch = BarrierBatchBeingPlanned::default();
        for ((resource_index, layer, level), scope) in &needs {
            let resource = &graph.resources[*resource_index];
            touched[*resource_index] = true;
            let subresource_index = resource.subresource_index(*level, *layer);
            written[*resource_index][subresource_index] |= scope.writes_anything();
            let state = &mut states[*resource_index][subresource_index];
            let barrier = state.barrier_before(scope);
            if let Some(barrier) = &barrier {
                add_to_the_batch(&mut batch, resource, *layer, *level, barrier);
            }
            state.after(scope, barrier.as_ref());
        }
        if pass.kind == GraphPassKind::MipChainFill {
            leave_the_filled_chain_as_its_fill_does(graph, pass, &mut states);
        }
        barriers_before.push(batch.planned());
    }
    let closing_barriers = close_the_graph(graph, &touched, &mut states);
    let states_left = states
        .iter()
        .map(|subresource_states| SubresourceState::standing_for_every_one_of(subresource_states))
        .collect();
    Ok(CompiledRenderGraph {
        order: order.to_vec(),
        barriers_before,
        closing_barriers,
        attachment_starts,
        states_left,
    })
}

/// Add `barrier` for `level` of `layer` of `resource` to `batch`.
fn add_to_the_batch(
    batch: &mut BarrierBatchBeingPlanned,
    resource: &GraphResource,
    layer: u32,
    level: u32,
    barrier: &BarrierNeeded,
) {
    match (resource.key, barrier.layouts) {
        (GraphResourceKey::Image(image), Some(layouts)) => batch.add_image_subresource(
            OneTransition {
                image,
                aspect: resource.aspect,
                src: barrier.src,
                dst: barrier.dst,
                layouts,
            },
            (layer, level),
        ),
        (GraphResourceKey::Image(image), None) => debug_assert!(
            false,
            "a barrier over image {image} with no layout, refused before any is planned"
        ),
        (GraphResourceKey::Buffer(buffer), _) => batch.add_buffer(buffer, barrier),
    }
}

/// Each subresource `pass` names, by resource, layer and level, with what
/// its accesses need of it together; refused where two of them need one
/// subresource in two layouts, and where one names an image as a buffer or a
/// buffer as an image.
fn what_each_subresource_needs(
    graph: &RenderGraphOfOneCompile,
    pass: &PassOfTheGraph,
) -> Result<BTreeMap<(usize, u32, u32), AccessScope>, String> {
    let mut needs: BTreeMap<(usize, u32, u32), AccessScope> = BTreeMap::new();
    for access in &pass.accesses {
        let resource = &graph.resources[access.resource];
        let scope = access.scope_over(resource);
        if resource.is_an_image() != scope.layout.is_some() {
            let (is, named_as) = if resource.is_an_image() {
                ("an image", "a buffer")
            } else {
                ("a buffer", "an image")
            };
            return Err(format!(
                "{:?} is {is}, and the pass names it as {named_as}",
                resource.name
            ));
        }
        for (layer, level) in access.subresources_of(resource) {
            match needs.entry((access.resource, layer, level)) {
                Entry::Vacant(first) => {
                    first.insert(scope);
                }
                Entry::Occupied(earlier) if earlier.get().layout != scope.layout => {
                    return Err(format!(
                        "level {level} of layer {layer} of {:?} is named in two layouts",
                        resource.name
                    ));
                }
                Entry::Occupied(mut earlier) => {
                    let together = earlier.get().together_with(scope);
                    earlier.insert(together);
                }
            }
        }
    }
    Ok(needs)
}

/// Refuse a copy or a mip-chain fill from an image no level or layer of
/// which `written` says anything wrote: it holds no pixels to read.
fn refuse_what_nothing_wrote(
    graph: &RenderGraphOfOneCompile,
    pass: &PassOfTheGraph,
    written: &[Vec<bool>],
) -> Result<(), String> {
    for access in pass
        .accesses
        .iter()
        .filter(|access| access.kind == GraphAccessKind::TransferSource)
    {
        let resource = &graph.resources[access.resource];
        if !resource.is_an_image() {
            continue;
        }
        if !written[access.resource].contains(&true) {
            return Err(match pass.kind {
                GraphPassKind::MipChainFill => format!(
                    "surface {} has never been written, so its level 0 holds nothing to fill \
                     the chain from",
                    resource.name
                ),
                _ => format!(
                    "surface {} has never been written, so it holds no pixels to copy",
                    resource.name
                ),
            });
        }
    }
    Ok(())
}

/// How each target of `pass` starts, as `written` finds it: a kept target
/// nothing has written is cleared as never written, and one whose contents
/// do not matter is too.
fn how_each_target_starts(
    graph: &RenderGraphOfOneCompile,
    pass: &PassOfTheGraph,
    written: &[Vec<bool>],
) -> Vec<AttachmentStart> {
    pass.accesses
        .iter()
        .filter_map(|access| {
            let (GraphAccessKind::ColorTarget { load } | GraphAccessKind::DepthTarget { load }) =
                access.kind
            else {
                return None;
            };
            let resource = &graph.resources[access.resource];
            Some(match load {
                TargetLoad::Clear => AttachmentStart::ClearedToItsValue,
                TargetLoad::DontCare => AttachmentStart::ClearedAsNeverWritten,
                TargetLoad::Keep => {
                    let index =
                        resource.subresource_index(access.levels.start, access.layers.start);
                    if !written[access.resource][index] {
                        AttachmentStart::ClearedAsNeverWritten
                    } else {
                        AttachmentStart::Loaded
                    }
                }
            })
        })
        .collect()
}

/// Leave the chain `pass` filled as the fill leaves it: each level but the
/// last moved to the transfer source layout and read by the blit filling
/// the level below it, the last still the destination of its blit.
fn leave_the_filled_chain_as_its_fill_does(
    graph: &RenderGraphOfOneCompile,
    pass: &PassOfTheGraph,
    states: &mut [Vec<SubresourceState>],
) {
    let transfer_read =
        StagesAndAccesses::of(VulkanStage::ALL_TRANSFER, VulkanAccess::TRANSFER_READ);
    for access in &pass.accesses {
        if !matches!(access.kind, GraphAccessKind::TransferDestination { .. }) {
            continue;
        }
        let resource = &graph.resources[access.resource];
        let last_level = access.levels.end - 1;
        for layer in access.layers.clone() {
            for level in access.levels.start..last_level {
                states[access.resource][resource.subresource_index(level, layer)] =
                    SubresourceState {
                        reads: transfer_read,
                        ..SubresourceState::visible_to(
                            VulkanLayout::TRANSFER_SRC_OPTIMAL,
                            transfer_read,
                        )
                    };
            }
        }
    }
}

/// The barriers that close the graph: each resource later work reads left
/// in the layout it rests in for its readers, its writes visible where they
/// read it, and each image left in more than one layout brought to rest in
/// one.
fn close_the_graph(
    graph: &RenderGraphOfOneCompile,
    touched: &[bool],
    states: &mut [Vec<SubresourceState>],
) -> BarrierBatch {
    let mut batch = BarrierBatchBeingPlanned::default();
    for (index, resource) in graph.resources.iter().enumerate() {
        if !touched[index] {
            continue;
        }
        let subresource_states = &mut states[index];
        let closing_access = match (resource.after_the_graph, resource.is_an_image()) {
            (AfterTheGraph::LeftForLaterReaders, false) => Some(AccessScope::only_reading(
                where_a_later_reader_reads_a_buffer(),
                None,
            )),
            (AfterTheGraph::LeftForLaterReaders, true) => Some(resting_for_its_readers(resource)),
            (AfterTheGraph::KeptAsLeft, true)
                if subresource_states
                    .iter()
                    .any(|state| state.layout != subresource_states[0].layout) =>
            {
                Some(resting_for_its_readers(resource))
            }
            _ => None,
        };
        let Some(closing_access) = closing_access else {
            continue;
        };
        for layer in 0..resource.array_layers {
            for level in 0..resource.mip_levels {
                let state = &mut subresource_states[resource.subresource_index(level, layer)];
                let barrier = state.barrier_before(&closing_access);
                if let Some(barrier) = &barrier {
                    add_to_the_batch(&mut batch, resource, layer, level, barrier);
                }
                // A later reader reads without telling the graph, so its read
                // is counted here for the next write to wait on.
                state.after(&closing_access, barrier.as_ref());
            }
        }
    }
    batch.planned()
}

/// `resource` read where a later reader reads it, in the layout it rests in
/// for them.
fn resting_for_its_readers(resource: &GraphResource) -> AccessScope {
    AccessScope::only_reading(
        where_a_later_reader_reads_an_image_in(resource.rests_in),
        Some(resource.rests_in),
    )
}
