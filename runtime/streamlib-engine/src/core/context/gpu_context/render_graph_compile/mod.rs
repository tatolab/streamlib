// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The compile of one submission's passes, across the nodes that run them,
//! into the barriers recorded before each pass and as the graph closes, the
//! rendering scopes its draws share, how each target starts and what is
//! stored of it, and the state the graph leaves each resource in.
//!
//! Pure data: a resource is named by its key and its shape, a pass by the
//! accesses it makes, and nothing here holds a device, an image or a
//! command buffer. Every barrier comes from the one table in
//! [`scope_of_an_access`], from the stages and accesses the passes declare
//! and the state each resource enters the graph in; none waits on every
//! earlier command.

mod barrier_planning;
mod compiles_kept;
mod depth_nothing_wrote;
mod kept_for_each_subresource;
mod kind_of_a_declared_access;
mod order_of_the_lists;
#[cfg(test)]
mod pass_order;
mod rendering_scopes;
mod scope_of_an_access;
mod state_of_each_resource;
mod subresource_states;
mod what_a_pass_needs;
mod what_is_read_after;

#[cfg(test)]
mod tests;

use std::ops::Range;

use streamlib_consumer_rhi::VulkanLayout;

use barrier_planning::BarrierBatchBeingPlanned;
pub(crate) use compiles_kept::{CompileFound, RenderGraphCompilesKept};
use depth_nothing_wrote::with_each_clear_of_depth_nothing_wrote_a_write;
use kept_for_each_subresource::Reached;
pub(crate) use kind_of_a_declared_access::{kind_of_the_access, shader_stages_of};
pub(crate) use order_of_the_lists::{
    ReadsAndWritesOfAGraph, order_of_the_lists, order_of_the_lists_with_those_run_after,
};
#[cfg(test)]
pub(crate) use pass_order::{dependencies_between_the_passes, keeps_every_dependency};
pub(crate) use rendering_scopes::RenderingScope;
use rendering_scopes::{
    draws_over_what_the_other_drew, storing_what_is_read_after, targets_of,
    writes_depth_the_scope_only_tests,
};
use scope_of_an_access::AccessScope;
pub(crate) use scope_of_an_access::{
    GraphAccessKind, TargetLoad, TargetStore, scope_of, where_a_later_reader_reads_an_image_in,
};
use scope_of_an_access::{
    where_a_later_reader_reads_a_buffer, where_a_later_reader_reads_an_acceleration_structure,
};
use state_of_each_resource::StateOfOneResource;
pub(crate) use subresource_states::{BarrierNeeded, SubresourceState, SubresourcesWritten};
use what_a_pass_needs::{NeedsOfAPass, what_the_pass_needs};
use what_is_read_after::passes_whose_writes_are_read;

use crate::vulkan::rhi::{BarrierBatch, ImageAspect, StagesAndAccesses, VulkanAccess, VulkanStage};

/// One image or buffer the graph's passes name, by its raw Vulkan handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum GraphResourceKey {
    Image(u64),
    Buffer(u64),
    /// A top-level acceleration structure, by the buffer it lies in.
    AccelerationStructure(u64),
}

impl GraphResourceKey {
    /// The image's or buffer's raw Vulkan handle.
    pub(crate) fn handle(self) -> u64 {
        match self {
            Self::Image(handle) | Self::Buffer(handle) | Self::AccelerationStructure(handle) => {
                handle
            }
        }
    }

    /// Where later work reads what this names, which is no image: what the
    /// graph's closing barrier makes its writes visible to.
    pub(crate) fn where_a_later_reader_reads_it(self) -> StagesAndAccesses {
        match self {
            Self::AccelerationStructure(_) => {
                where_a_later_reader_reads_an_acceleration_structure()
            }
            Self::Image(_) | Self::Buffer(_) => where_a_later_reader_reads_a_buffer(),
        }
    }
}

/// What follows the graph that reads a resource it wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AfterTheGraph {
    /// Kept in the state the graph leaves it in; an image left in more than
    /// one layout across its subresources rests in one.
    KeptAsLeft,
    /// Written and read by the graph's passes alone: nothing reads what it
    /// holds once they have run, and none of them reads what it held before,
    /// as though nothing had written it.
    HeldForThePassesAlone,
    /// Read by later work, on this queue, in another process or by the
    /// host: an image is left in the layout it rests in for its readers, and
    /// an image's or a buffer's writes are made visible where they read it.
    LeftForLaterReaders,
    /// An image left as [`Self::LeftForLaterReaders`] leaves one, but in the
    /// layout it entered in, or in `GENERAL` where it entered in none.
    LeftInTheLayoutItEnteredIn,
}

/// One resource the graph's passes name.
#[derive(Clone, Debug)]
pub(crate) struct GraphResource {
    pub(crate) key: GraphResourceKey,
    /// What the reference calls it; a refusal is named by the caller, from its
    /// place.
    #[cfg(test)]
    pub(crate) name: String,
    /// 1 for a buffer.
    pub(crate) mip_levels: u32,
    /// 1 for a buffer.
    pub(crate) array_layers: u32,
    pub(crate) aspect: ImageAspect,
    /// The state every subresource enters the graph in.
    pub(crate) entry: SubresourceState,
    /// Which subresources anything wrote before the graph.
    pub(crate) written_before: SubresourcesWritten,
    /// The layout an image rests in for its readers.
    pub(crate) rests_in: VulkanLayout,
    pub(crate) after_the_graph: AfterTheGraph,
}

impl GraphResource {
    pub(crate) fn is_an_image(&self) -> bool {
        matches!(self.key, GraphResourceKey::Image(_))
    }

    /// The layout an image is left in for its readers.
    fn layout_its_readers_find_it_in(&self) -> VulkanLayout {
        match (self.after_the_graph, self.entry.layout) {
            (AfterTheGraph::LeftInTheLayoutItEnteredIn, VulkanLayout::UNDEFINED) => {
                VulkanLayout::GENERAL
            }
            (AfterTheGraph::LeftInTheLayoutItEnteredIn, entered_in) => entered_in,
            _ => self.rests_in,
        }
    }

    /// Whether the compile finds it as it finds `other`: whether they differ
    /// at most in the image or buffer they are.
    fn compiles_as(&self, other: &Self) -> bool {
        // Named without `..`, so a field added is compared or left out here
        // by name.
        let Self {
            key,
            #[cfg(test)]
                name: _,
            mip_levels,
            array_layers,
            aspect,
            entry,
            written_before,
            rests_in,
            after_the_graph,
        } = self;
        std::mem::discriminant(key) == std::mem::discriminant(&other.key)
            && *mip_levels == other.mip_levels
            && *array_layers == other.array_layers
            && *aspect == other.aspect
            && *entry == other.entry
            && *written_before == other.written_before
            && *rests_in == other.rests_in
            && *after_the_graph == other.after_the_graph
    }

    /// Whether a pass of the graph may read what it held before the graph.
    fn may_be_read_as_it_enters(&self) -> bool {
        self.after_the_graph != AfterTheGraph::HeldForThePassesAlone
    }

    fn subresource_count(&self) -> usize {
        (self.mip_levels * self.array_layers) as usize
    }

    fn subresource_index(&self, level: u32, layer: u32) -> usize {
        (layer * self.mip_levels + level) as usize
    }

    /// Each layer and level, layer by layer.
    fn every_subresource(&self) -> impl Iterator<Item = (u32, u32)> + use<> {
        each_layer_and_level(0..self.mip_levels, 0..self.array_layers)
    }
}

/// Each of `levels` of each of `layers`, as `(layer, level)`, layer by layer.
fn each_layer_and_level(
    levels: Range<u32>,
    layers: Range<u32>,
) -> impl Iterator<Item = (u32, u32)> {
    layers.flat_map(move |layer| levels.clone().map(move |level| (layer, level)))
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
    /// The slice of a volume a target draws into, whose image has the one
    /// layer; `None` for every other access.
    pub(crate) volume_slice: Option<u32>,
}

impl GraphAccess {
    /// The one level and layer, or slice, a target draws into.
    fn what_it_names(&self) -> (usize, &Range<u32>, &Range<u32>, Option<u32>) {
        (self.resource, &self.levels, &self.layers, self.volume_slice)
    }

    /// What the access needs of each subresource of `resource` it names.
    pub(crate) fn scope_over(&self, resource: &GraphResource) -> AccessScope {
        let scope = scope_of(self.kind, self.shader_stages, resource.is_an_image());
        AccessScope {
            discards: scope.discards && !self.leaves_texels_alone,
            ..scope
        }
    }

    /// Whether the access names every level and layer of `resource`, as every
    /// access of a buffer does.
    fn covers_the_whole_of(&self, resource: &GraphResource) -> bool {
        !resource.is_an_image()
            || (self.levels == (0..resource.mip_levels)
                && self.layers == (0..resource.array_layers))
    }

    /// Each layer and level of `resource` the access names, layer by layer;
    /// the one there is for a buffer.
    pub(crate) fn subresources_of(
        &self,
        resource: &GraphResource,
    ) -> impl Iterator<Item = (u32, u32)> + use<> {
        if resource.is_an_image() {
            each_layer_and_level(self.levels.clone(), self.layers.clone())
        } else {
            each_layer_and_level(0..1, 0..1)
        }
    }
}

/// What a pass of the graph runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GraphPassKind {
    /// A draw over `extent` pixels of its targets.
    Raster {
        extent: (u32, u32),
    },
    Compute,
    Copy,
    /// Every level below level 0 filled from the one above it, each read as
    /// the source of the next once written.
    MipChainFill,
    Clear,
    /// Meshes of a scene built again and the scene placed over them.
    MeshesBuiltAgain,
}

/// One pass of the graph.
#[derive(Clone, Debug)]
pub(crate) struct PassOfTheGraph {
    /// What the golden lists call it; a refusal is named by the caller, from
    /// its place.
    #[cfg(test)]
    pub(crate) name: String,
    pub(crate) kind: GraphPassKind,
    pub(crate) accesses: Vec<GraphAccess>,
}

impl PassOfTheGraph {
    /// Whether it runs the same accesses `other` does, whatever either is
    /// called.
    fn compiles_as(&self, other: &Self) -> bool {
        let Self {
            #[cfg(test)]
                name: _,
            kind,
            accesses,
        } = self;
        *kind == other.kind && *accesses == other.accesses
    }
}

/// Every resource and pass of one compile, the passes in node order and
/// each node's in the order it declared them.
#[derive(Clone, Debug, Default)]
pub(crate) struct RenderGraphOfOneCompile {
    pub(crate) resources: Vec<GraphResource>,
    pub(crate) passes: Vec<PassOfTheGraph>,
}

impl RenderGraphOfOneCompile {
    /// Whether it compiles to what `other` does: the same passes over
    /// resources alike in all but which image or buffer each is, every one
    /// entering in the same state.
    fn compiles_as(&self, other: &Self) -> bool {
        let Self { resources, passes } = self;
        // The resources first: ticks of one program differ in the states
        // theirs enter in far more often than in their passes.
        resources.len() == other.resources.len()
            && passes.len() == other.passes.len()
            && resources
                .iter()
                .zip(&other.resources)
                .all(|(resource, other)| resource.compiles_as(other))
            && passes
                .iter()
                .zip(&other.passes)
                .all(|(pass, other)| pass.compiles_as(other))
    }
}

/// Barriers naming each image and buffer by its place among the graph's
/// resources, so one compile serves every graph alike in all but those.
pub(crate) type GraphBarrierBatch = BarrierBatch<usize>;

/// How a target starts its pass, in the order the pass names its targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AttachmentStart {
    /// Cleared to the value the pass declares.
    ClearedToItsValue,
    /// Cleared to the kernel's value for a target nothing has written.
    ClearedAsNeverWritten,
    /// Drawn over what it holds.
    Loaded,
    /// Drawn into whatever it holds, which is not kept.
    NotCaredFor,
}

/// The graph compiled.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CompiledRenderGraph {
    /// The passes that run, by their place among the graph's, in the order
    /// they run: every one but those whose writes nothing reads.
    pub(crate) order: Vec<usize>,
    /// The barriers before each pass, by its place in `order`.
    pub(crate) barriers_before: Vec<GraphBarrierBatch>,
    pub(crate) closing_barriers: GraphBarrierBatch,
    /// How each target of each pass starts, by its place in `order`.
    pub(crate) attachment_starts: Vec<Vec<AttachmentStart>>,
    /// The rendering scopes, in order, every raster pass in one: a scope of
    /// more than one pass records no barrier between them.
    pub(crate) rendering_scopes: Vec<RenderingScope>,
    /// The state each resource is left in, by its place among the graph's.
    pub(crate) states_left: Vec<SubresourceState>,
    /// Which subresources of each resource anything has written once the
    /// graph ran, by its place among the graph's.
    pub(crate) written_after: Vec<SubresourcesWritten>,
    /// What the passes that run read and write, for the lists of one compile
    /// to be ordered by.
    pub(crate) reads_and_writes: ReadsAndWritesOfAGraph,
}

impl CompiledRenderGraph {
    /// Whether a recording of this is, command for command, one of `other`:
    /// the passes in one order, behind the same barriers and in the same
    /// rendering scopes, with their targets started and stored alike.
    pub(crate) fn records_what(&self, other: &Self) -> bool {
        let Self {
            order,
            barriers_before,
            closing_barriers,
            attachment_starts,
            rendering_scopes,
            states_left: _,
            written_after: _,
            reads_and_writes: _,
        } = self;
        *order == other.order
            && *barriers_before == other.barriers_before
            && *closing_barriers == other.closing_barriers
            && *attachment_starts == other.attachment_starts
            && *rendering_scopes == other.rendering_scopes
    }
}

/// Why the graph refused a pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RenderGraphRefused {
    /// The pass, by its place among the graph's.
    pub(crate) pass: usize,
    pub(crate) why: WhyAPassIsRefused,
}

/// What the graph found wrong with a pass's use of one resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WhyAPassIsRefused {
    /// The resource, by its place among the graph's.
    pub(crate) resource: usize,
    what: WhatIsWrongWithAnAccess,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WhatIsWrongWithAnAccess {
    AnImageNamedAsABuffer,
    ABufferNamedAsAnImage,
    NamedInTwoLayouts { level: u32, layer: u32 },
    NothingToFillTheChainFrom,
    NoPixelsToCopy,
}

impl WhyAPassIsRefused {
    /// The refusal in words, its resource the surface `surface_id`.
    pub(crate) fn said_of(self, surface_id: &str) -> String {
        match self.what {
            WhatIsWrongWithAnAccess::AnImageNamedAsABuffer => {
                format!("{surface_id:?} is an image, and the pass names it as a buffer")
            }
            WhatIsWrongWithAnAccess::ABufferNamedAsAnImage => {
                format!("{surface_id:?} is a buffer, and the pass names it as an image")
            }
            WhatIsWrongWithAnAccess::NamedInTwoLayouts { level, layer } => {
                format!("level {level} of layer {layer} of {surface_id:?} is named in two layouts")
            }
            WhatIsWrongWithAnAccess::NothingToFillTheChainFrom => format!(
                "surface {surface_id} has never been written where the pass reads it, so its level 0 holds nothing to \
                 fill the chain from"
            ),
            WhatIsWrongWithAnAccess::NoPixelsToCopy => format!(
                "surface {surface_id} has never been written where the pass reads it, so it holds \
                 no pixels to copy"
            ),
        }
    }
}

/// Compile `graph` with its passes in the order it holds them, but that a
/// raster pass that draws over just what the pass before it drew, and needs
/// no barrier to, runs right after that one, ahead of passes it shares
/// nothing written with: the two then draw in one rendering scope. A pass
/// whose writes nothing reads does not run.
pub(crate) fn compile_the_render_graph(
    graph: &RenderGraphOfOneCompile,
) -> Result<CompiledRenderGraph, RenderGraphRefused> {
    let declared = (0..graph.passes.len()).collect();
    compile_the_passes(graph, declared, MayAPassMoveUp::ToShareARenderingScope)
}

/// Compile `graph` with its passes run in `order`, which names each once,
/// but for those whose writes nothing reads.
#[cfg(test)]
pub(crate) fn compile_the_render_graph_in_order(
    graph: &RenderGraphOfOneCompile,
    order: &[usize],
) -> Result<CompiledRenderGraph, RenderGraphRefused> {
    compile_the_passes(graph, order.to_vec(), MayAPassMoveUp::Never)
}

/// Whether a pass may run ahead of passes before it in the order given.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MayAPassMoveUp {
    ToShareARenderingScope,
    #[cfg(test)]
    Never,
}

fn compile_the_passes(
    graph: &RenderGraphOfOneCompile,
    order: Vec<usize>,
    may_move_up: MayAPassMoveUp,
) -> Result<CompiledRenderGraph, RenderGraphRefused> {
    let graph = &*with_each_clear_of_depth_nothing_wrote_a_write(graph, &order);
    let needs_of_each_pass = what_each_pass_needs(graph)?;
    let mut to_run = passes_whose_writes_are_read(graph, &needs_of_each_pass, &order);
    let mut compiled = PassesCompiledSoFar::entering(graph, &needs_of_each_pass);
    while !to_run.is_empty() {
        match compiled.place_of_the_pass_joining_the_open_scope(&to_run, may_move_up) {
            Some(place) => compiled.run_in_the_open_scope(to_run.remove(place)),
            None => compiled.run_behind_its_barriers(to_run.remove(0))?,
        }
    }
    Ok(compiled.closed())
}

/// What each pass of `graph` needs, in the order it holds them.
fn what_each_pass_needs(
    graph: &RenderGraphOfOneCompile,
) -> Result<Vec<NeedsOfAPass>, RenderGraphRefused> {
    let mut place_among_the_needs = vec![None; graph.resources.len()];
    graph
        .passes
        .iter()
        .enumerate()
        .map(|(pass, named)| {
            what_the_pass_needs(graph, named, &mut place_among_the_needs)
                .map_err(|why| RenderGraphRefused { pass, why })
        })
        .collect()
}

/// What the passes of `graph` that run read and write, the same whether or
/// not `graph` compiles from the states its resources enter in. Refused for a
/// pass no such state lets run.
pub(crate) fn what_the_passes_read_and_write(
    graph: &RenderGraphOfOneCompile,
) -> Result<ReadsAndWritesOfAGraph, RenderGraphRefused> {
    let order: Vec<usize> = (0..graph.passes.len()).collect();
    let graph = &*with_each_clear_of_depth_nothing_wrote_a_write(graph, &order);
    let needs_of_each_pass = what_each_pass_needs(graph)?;
    let to_run = passes_whose_writes_are_read(graph, &needs_of_each_pass, &order);
    Ok(ReadsAndWritesOfAGraph::of_the_passes(
        graph,
        &needs_of_each_pass,
        &to_run,
    ))
}

/// The passes of a graph compiled one after another, and what those so far
/// left every subresource in.
struct PassesCompiledSoFar<'graph> {
    graph: &'graph RenderGraphOfOneCompile,
    needs_of_each_pass: &'graph [NeedsOfAPass],
    /// By the resource's place among the graph's.
    states: Vec<StateOfOneResource>,
    order: Vec<usize>,
    barriers_before: Vec<GraphBarrierBatch>,
    attachment_starts: Vec<Vec<AttachmentStart>>,
    /// The passes of each rendering scope, by their places in `order`.
    rendering_scopes: Vec<Range<usize>>,
}

impl<'graph> PassesCompiledSoFar<'graph> {
    fn entering(
        graph: &'graph RenderGraphOfOneCompile,
        needs_of_each_pass: &'graph [NeedsOfAPass],
    ) -> Self {
        let pass_count = graph.passes.len();
        Self {
            graph,
            needs_of_each_pass,
            states: graph
                .resources
                .iter()
                .map(StateOfOneResource::as_it_enters)
                .collect(),
            order: Vec::with_capacity(pass_count),
            barriers_before: Vec::with_capacity(pass_count),
            attachment_starts: Vec::with_capacity(pass_count),
            rendering_scopes: Vec::new(),
        }
    }

    /// The place in `to_run` of the pass that draws next in the rendering
    /// scope the latest pass left open: the first of them, or where
    /// `may_move_up` lets it, the first later one that may run ahead of every
    /// pass before it.
    fn place_of_the_pass_joining_the_open_scope(
        &self,
        to_run: &[usize],
        may_move_up: MayAPassMoveUp,
    ) -> Option<usize> {
        let latest = &self.graph.passes[*self.order.last()?];
        let opened_it = &self.graph.passes[self.order[self.rendering_scopes.last()?.start]];
        let candidates = match may_move_up {
            MayAPassMoveUp::ToShareARenderingScope => to_run,
            #[cfg(test)]
            MayAPassMoveUp::Never => &to_run[..1],
        };
        candidates.iter().enumerate().position(|(place, &pass)| {
            draws_over_what_the_other_drew(&self.graph.passes[pass], latest)
                && !writes_depth_the_scope_only_tests(&self.graph.passes[pass], opened_it)
                && self.needs_no_barrier_but_on_its_targets(pass)
                && to_run[..place].iter().all(|&passed| {
                    self.needs_of_each_pass[passed]
                        .may_run_in_either_order_with(&self.needs_of_each_pass[pass])
                })
        })
    }

    /// Whether `pass` finds everything it names but its targets as it needs
    /// it: a rendering scope holds no barrier, and orders one draw's writes of
    /// its targets before the next draw's by itself.
    fn needs_no_barrier_but_on_its_targets(&self, pass: usize) -> bool {
        self.needs_of_each_pass[pass]
            .each()
            .all(|(resource, reached, scope)| {
                scope.is_a_target()
                    || !self.states[resource].needs_a_barrier_before(
                        &self.graph.resources[resource],
                        reached,
                        scope,
                    )
            })
    }

    /// Run `pass` next in the rendering scope left open, behind no barrier.
    fn run_in_the_open_scope(&mut self, pass: usize) {
        let starts = how_each_target_starts(self.graph, &self.graph.passes[pass], &self.states);
        self.attachment_starts.push(starts);
        for (resource, reached, scope) in self.needs_of_each_pass[pass].each() {
            self.states[resource].access_behind_no_barrier(
                &self.graph.resources[resource],
                reached,
                scope,
            );
        }
        self.barriers_before.push(GraphBarrierBatch::default());
        self.order.push(pass);
        if let Some(scope) = self.rendering_scopes.last_mut() {
            scope.end = self.order.len();
        }
    }

    /// Run `pass_index` next behind the barriers it needs, a raster pass in a
    /// rendering scope it opens.
    fn run_behind_its_barriers(&mut self, pass_index: usize) -> Result<(), RenderGraphRefused> {
        let graph = self.graph;
        let pass = &graph.passes[pass_index];
        refuse_what_nothing_wrote(graph, pass, &self.states).map_err(|why| RenderGraphRefused {
            pass: pass_index,
            why,
        })?;
        self.attachment_starts
            .push(how_each_target_starts(graph, pass, &self.states));
        let mut batch = BarrierBatchBeingPlanned::default();
        for (resource, reached, scope) in self.needs_of_each_pass[pass_index].each() {
            self.states[resource].access(graph, resource, reached, scope, &mut batch);
        }
        if pass.kind == GraphPassKind::MipChainFill {
            leave_the_filled_chain_as_its_fill_does(graph, pass, &mut self.states);
        }
        self.barriers_before.push(batch.planned());
        self.order.push(pass_index);
        if matches!(pass.kind, GraphPassKind::Raster { .. }) {
            self.rendering_scopes
                .push(self.order.len() - 1..self.order.len());
        }
        Ok(())
    }

    /// The graph compiled, every pass run.
    fn closed(mut self) -> CompiledRenderGraph {
        let closing_barriers = close_the_graph(self.graph, &mut self.states);
        let rendering_scopes = storing_what_is_read_after(
            self.graph,
            self.needs_of_each_pass,
            &self.order,
            self.rendering_scopes,
        );
        CompiledRenderGraph {
            reads_and_writes: ReadsAndWritesOfAGraph::of_the_passes(
                self.graph,
                self.needs_of_each_pass,
                &self.order,
            ),
            order: self.order,
            barriers_before: self.barriers_before,
            closing_barriers,
            attachment_starts: self.attachment_starts,
            rendering_scopes,
            states_left: self
                .states
                .iter()
                .map(StateOfOneResource::standing_for_every_subresource)
                .collect(),
            written_after: self
                .states
                .iter()
                .zip(&self.graph.resources)
                .map(|(state, resource)| state.subresources_written(resource))
                .collect(),
        }
    }
}

/// Refuse a copy or a mip-chain fill where `states` says nothing wrote any
/// level or layer it reads of its source: there are no pixels to read.
fn refuse_what_nothing_wrote(
    graph: &RenderGraphOfOneCompile,
    pass: &PassOfTheGraph,
    states: &[StateOfOneResource],
) -> Result<(), WhyAPassIsRefused> {
    for access in pass
        .accesses
        .iter()
        .filter(|access| access.kind == GraphAccessKind::TransferSource)
    {
        let resource = &graph.resources[access.resource];
        if !resource.is_an_image() {
            continue;
        }
        let any_it_reads_is_written = access
            .subresources_of(resource)
            .any(|subresource| states[access.resource].was_written_at(resource, subresource));
        if !any_it_reads_is_written {
            return Err(WhyAPassIsRefused {
                resource: access.resource,
                what: match pass.kind {
                    GraphPassKind::MipChainFill => {
                        WhatIsWrongWithAnAccess::NothingToFillTheChainFrom
                    }
                    _ => WhatIsWrongWithAnAccess::NoPixelsToCopy,
                },
            });
        }
    }
    Ok(())
}

/// How each target of `pass` starts, as `states` finds it: a kept target
/// nothing has written is cleared as never written.
fn how_each_target_starts(
    graph: &RenderGraphOfOneCompile,
    pass: &PassOfTheGraph,
    states: &[StateOfOneResource],
) -> Vec<AttachmentStart> {
    targets_of(pass)
        .map(|(access, load, _)| match load {
            TargetLoad::Clear => AttachmentStart::ClearedToItsValue,
            TargetLoad::DontCare => AttachmentStart::NotCaredFor,
            TargetLoad::Keep => {
                let resource = &graph.resources[access.resource];
                let drawn = (access.layers.start, access.levels.start);
                if states[access.resource].was_written_at(resource, drawn) {
                    AttachmentStart::Loaded
                } else {
                    AttachmentStart::ClearedAsNeverWritten
                }
            }
        })
        .collect()
}

/// Leave the chain `pass` filled as the fill leaves it: each level but the
/// last moved to the transfer source layout and read by the blit filling
/// the level below it, the last still the destination of its blit.
fn leave_the_filled_chain_as_its_fill_does(
    graph: &RenderGraphOfOneCompile,
    pass: &PassOfTheGraph,
    states: &mut [StateOfOneResource],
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
                states[access.resource].leave_one_subresource_in(
                    resource,
                    (layer, level),
                    SubresourceState {
                        reads: transfer_read,
                        ..SubresourceState::visible_to(
                            VulkanLayout::TRANSFER_SRC_OPTIMAL,
                            transfer_read,
                        )
                    },
                );
            }
        }
    }
}

/// The barriers that close the graph: each resource later work reads left
/// in the layout it rests in for its readers, its writes visible where they
/// read it, and each image left in more than one layout brought to rest in
/// one. An image or buffer that holds nothing and that no pass that ran
/// touched is left as it entered: a barrier over it would have later work
/// take it for written.
fn close_the_graph(
    graph: &RenderGraphOfOneCompile,
    states: &mut [StateOfOneResource],
) -> GraphBarrierBatch {
    let mut batch = BarrierBatchBeingPlanned::default();
    for (index, resource) in graph.resources.iter().enumerate() {
        let state = &mut states[index];
        if state.is_as_never_touched() {
            continue;
        }
        let closing_access = match (resource.after_the_graph, resource.is_an_image()) {
            (AfterTheGraph::LeftForLaterReaders, false) => Some(AccessScope::only_reading(
                resource.key.where_a_later_reader_reads_it(),
                None,
            )),
            (
                AfterTheGraph::LeftForLaterReaders | AfterTheGraph::LeftInTheLayoutItEnteredIn,
                true,
            ) => Some(resting_for_its_readers(resource)),
            (AfterTheGraph::KeptAsLeft | AfterTheGraph::HeldForThePassesAlone, true)
                if state.is_in_more_than_one_layout() =>
            {
                Some(resting_for_its_readers(resource))
            }
            _ => None,
        };
        let Some(closing_access) = closing_access else {
            continue;
        };
        // A later reader reads without telling the graph, so its read is
        // counted here for the next write to wait on.
        state.access(graph, index, Reached::TheWhole, &closing_access, &mut batch);
    }
    batch.planned()
}

/// `resource` read where a later reader reads it, in the layout it rests in
/// for them.
fn resting_for_its_readers(resource: &GraphResource) -> AccessScope {
    let layout = resource.layout_its_readers_find_it_in();
    AccessScope::only_reading(where_a_later_reader_reads_an_image_in(layout), Some(layout))
}
