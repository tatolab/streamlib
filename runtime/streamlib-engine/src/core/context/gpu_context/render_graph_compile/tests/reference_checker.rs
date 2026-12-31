// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A second reading of a compiled graph, written apart from the compile: it
//! runs the barriers and passes in order over every subresource as the
//! Vulkan memory model reads them, each earlier access tracked on its own,
//! and names the first access that would race, read a layout it is not in,
//! or read what a discard, or a target not stored, threw away.

use std::collections::{BTreeMap, BTreeSet};

use streamlib_consumer_rhi::VulkanLayout;

use super::super::scope_of_an_access::{
    AccessScope, FRAGMENT_TESTS, scope_of, where_a_later_reader_reads_a_buffer,
    where_a_later_reader_reads_an_acceleration_structure, where_a_later_reader_reads_an_image_in,
};
use super::super::subresource_states::LastWrite;
use super::super::{
    AfterTheGraph, AttachmentStart, CompiledRenderGraph, GraphAccess, GraphAccessKind,
    GraphBarrierBatch, GraphPassKind, GraphResource, GraphResourceKey, PassOfTheGraph,
    RenderGraphOfOneCompile, RenderingScope, SubresourcesWritten, TargetLoad, TargetStore,
};
use super::contents_checker::check_what_each_pass_reads_and_the_graph_leaves;
use crate::vulkan::rhi::{AttachmentStore, StagesAndAccesses, VulkanAccess, VulkanStage};

/// One subresource: a resource by its place among the graph's, then a
/// level, then a layer.
pub(super) type SubresourceKey = (usize, u32, u32);

/// One earlier access to a subresource, and how far barriers carried it.
#[derive(Clone, Debug)]
struct EarlierAccess {
    stages: u64,
    /// The accesses it wrote; 0 for a read.
    written: u64,
    /// Every stage a chain of barriers orders it before.
    ordered_before: u64,
    /// Whether a barrier made the write available.
    available: bool,
    /// Each stage and access pair the write was made visible to.
    visible_to: Vec<(u64, u64)>,
}

impl EarlierAccess {
    fn written_in(scope: StagesAndAccesses) -> Self {
        Self {
            stages: scope.stages.0,
            written: scope.accesses.0,
            ordered_before: 0,
            available: false,
            visible_to: Vec::new(),
        }
    }

    fn read_in(stages: VulkanStage) -> Self {
        Self::written_in(StagesAndAccesses::of(stages, VulkanAccess::NONE))
    }

    /// A write a barrier made visible to `readers`.
    fn visible_to(readers: StagesAndAccesses) -> Self {
        Self {
            stages: readers.stages.0,
            written: VulkanAccess::MEMORY_WRITE.0,
            ordered_before: readers.stages.0,
            available: true,
            visible_to: vec![(readers.stages.0, readers.accesses.0)],
        }
    }

    /// A write in no command of any queue here, over before the graph was
    /// submitted: nothing is left to wait on, and no access here sees it until
    /// a barrier names where.
    fn written_outside_every_queue() -> Self {
        Self {
            stages: VulkanStage::NONE.0,
            written: VulkanAccess::MEMORY_WRITE.0,
            ordered_before: u64::MAX,
            available: true,
            visible_to: Vec::new(),
        }
    }

    fn is_a_write(&self) -> bool {
        self.written != 0
    }

    fn ordered_before_all_of(&self, stages: u64) -> bool {
        stages & !self.ordered_before == 0
    }

    fn visible_to_all_of(&self, stages: u64, accesses: u64) -> bool {
        each_bit_of(stages).all(|stage| {
            each_bit_of(accesses).all(|access| {
                self.visible_to
                    .iter()
                    .any(|(visible_stages, visible_accesses)| {
                        visible_stages & stage != 0 && visible_accesses & access != 0
                    })
            })
        })
    }
}

/// What the reference knows of one subresource.
#[derive(Clone, Debug)]
struct ReferenceSubresource {
    layout: VulkanLayout,
    latest_write: Option<EarlierAccess>,
    /// Every read since the latest write.
    reads_since: Vec<EarlierAccess>,
    /// Whether something wrote what it holds.
    holds_something: bool,
    /// Whether a discard threw away what something wrote.
    discarded_what_was_written: bool,
    /// Whether the pass whose target was not stored declared it so.
    discarded_as_declared: bool,
}

fn each_bit_of(bits: u64) -> impl Iterator<Item = u64> {
    (0..64)
        .map(|bit| 1u64 << bit)
        .filter(move |flag| bits & flag != 0)
}

/// Each subresource an access names, as its scope.
pub(super) fn subresources_named(
    graph: &RenderGraphOfOneCompile,
    access: &super::super::GraphAccess,
) -> (AccessScope, Vec<SubresourceKey>) {
    let resource = &graph.resources[access.resource];
    let is_an_image = matches!(resource.key, GraphResourceKey::Image(_));
    let mut scope = scope_of(access.kind, access.shader_stages, is_an_image);
    // What a pass does not reach keeps what it holds, whatever the pass
    // does with the texels it does reach.
    if access.leaves_texels_alone {
        scope.discards = false;
    }
    let (levels, layers) = if is_an_image {
        (access.levels.clone(), access.layers.clone())
    } else {
        (0..1, 0..1)
    };
    let keys = layers
        .flat_map(|layer| {
            levels
                .clone()
                .map(move |level| (access.resource, level, layer))
        })
        .collect();
    (scope, keys)
}

/// Check `compiled`, compiled from `graph`, against the reference: the
/// first wrong thing it finds, named, that it reads and leaves other than
/// declared among them.
pub(super) fn check_against_the_reference(
    graph: &RenderGraphOfOneCompile,
    compiled: &CompiledRenderGraph,
) -> Result<(), String> {
    let mut subresources = entering_the_graph(graph);
    run_the_compiled_graph(graph, compiled, &mut subresources)?;
    check_what_each_pass_reads_and_the_graph_leaves(graph, compiled)
}

/// Check `later`, compiled from `later_graph`, run after `earlier`, compiled
/// from `earlier_graph`, over the same resources, with every reader the
/// earlier graph left its resources for reading them in between: the
/// reference carries what it knows across, whatever state the later graph
/// was told its resources enter in.
pub(super) fn check_one_graph_after_another(
    (earlier_graph, earlier): (&RenderGraphOfOneCompile, &CompiledRenderGraph),
    (later_graph, later): (&RenderGraphOfOneCompile, &CompiledRenderGraph),
) -> Result<(), String> {
    let mut subresources = entering_the_graph(earlier_graph);
    run_the_compiled_graph(earlier_graph, earlier, &mut subresources)
        .map_err(|why| format!("the earlier graph: {why}"))?;
    // A target its pass declared not kept holds whatever it holds, for
    // whatever reads it next.
    for ((index, level, layer), subresource) in &mut subresources {
        subresource.holds_something =
            holds_something_as_it_enters(&later_graph.resources[*index], *level, *layer);
        subresource.discarded_what_was_written = false;
    }
    for ((index, level, layer), subresource) in &mut subresources {
        let resource = &earlier_graph.resources[*index];
        if !left_for_later_readers(resource)
            || !holds_or_was_touched_by(earlier_graph, earlier, *index)
        {
            continue;
        }
        let (readers, layout) = match resource.key {
            GraphResourceKey::Image(_) => {
                let layout = layout_later_readers_read_in(resource);
                (where_a_later_reader_reads_an_image_in(layout), Some(layout))
            }
            GraphResourceKey::Buffer(_) => (where_a_later_reader_reads_a_buffer(), None),
            GraphResourceKey::AccelerationStructure(_) => {
                (where_a_later_reader_reads_an_acceleration_structure(), None)
            }
        };
        for stage in each_bit_of(readers.stages.0) {
            let read = AccessScope {
                reads: StagesAndAccesses::of(VulkanStage(stage), readers.accesses),
                writes: StagesAndAccesses::NOTHING,
                waits_in: StagesAndAccesses::NOTHING,
                layout,
                discards: false,
            };
            check_one_access(subresource, &read).map_err(|why| {
                format!("a later reader of level {level} of layer {layer} of {index}: {why}")
            })?;
            record_one_access(subresource, &read);
        }
    }
    run_the_compiled_graph(later_graph, later, &mut subresources)
        .map_err(|why| format!("the later graph: {why}"))
}

/// Whether later work reads what `resource` is left holding without its
/// states telling it how.
fn left_for_later_readers(resource: &GraphResource) -> bool {
    matches!(
        resource.after_the_graph,
        AfterTheGraph::LeftForLaterReaders | AfterTheGraph::LeftInTheLayoutItEnteredIn
    )
}

/// The layout the later readers of `resource`, an image, read it in: a
/// layout to come back to is the one it entered in, and `GENERAL` serves
/// where that is none.
fn layout_later_readers_read_in(resource: &GraphResource) -> VulkanLayout {
    if resource.after_the_graph != AfterTheGraph::LeftInTheLayoutItEnteredIn {
        resource.rests_in
    } else if resource.entry.layout == VulkanLayout::UNDEFINED {
        VulkanLayout::GENERAL
    } else {
        resource.entry.layout
    }
}

/// Whether a pass `compiled` runs names the resource at `index` of `graph`, or
/// one it leaves out does and the resource entered holding something: there is
/// nothing to leave for a reader in one nothing has written.
fn holds_or_was_touched_by(
    graph: &RenderGraphOfOneCompile,
    compiled: &CompiledRenderGraph,
    index: usize,
) -> bool {
    let names_it =
        |pass: &PassOfTheGraph| pass.accesses.iter().any(|access| access.resource == index);
    compiled
        .order
        .iter()
        .any(|&pass| names_it(&graph.passes[pass]))
        || (!graph.resources[index].entry.was_never_written() && graph.passes.iter().any(names_it))
}

/// Every subresource of `graph`'s resources, in the state each enters in.
fn entering_the_graph(
    graph: &RenderGraphOfOneCompile,
) -> BTreeMap<SubresourceKey, ReferenceSubresource> {
    let mut subresources: BTreeMap<SubresourceKey, ReferenceSubresource> = BTreeMap::new();
    for (index, resource) in graph.resources.iter().enumerate() {
        for layer in 0..resource.array_layers {
            for level in 0..resource.mip_levels {
                subresources.insert((index, level, layer), entering(resource, level, layer));
            }
        }
    }
    subresources
}

/// Run `compiled`, compiled from `graph`, over `subresources` as an earlier
/// graph or their entry left them.
fn run_the_compiled_graph(
    graph: &RenderGraphOfOneCompile,
    compiled: &CompiledRenderGraph,
    subresources: &mut BTreeMap<SubresourceKey, ReferenceSubresource>,
) -> Result<(), String> {
    check_the_rendering_scopes(graph, compiled)?;
    for (place, &pass_index) in compiled.order.iter().enumerate() {
        let pass = &graph.passes[pass_index];
        run_the_barriers(&compiled.barriers_before[place], subresources)
            .map_err(|why| format!("before {}: {why}", pass.name))?;
        let mut accesses_of_the_pass: BTreeMap<SubresourceKey, Vec<AccessScope>> = BTreeMap::new();
        let depth_it_clears = depth_only_tested_that_starts_cleared(pass, compiled, place);
        for access in &pass.accesses {
            let (mut scope, keys) = subresources_named(graph, access);
            if depth_it_clears.is_some_and(|cleared| std::ptr::eq(cleared, access)) {
                scope.writes = StagesAndAccesses::of(
                    scope.reads.stages,
                    VulkanAccess::DEPTH_STENCIL_ATTACHMENT_WRITE,
                );
            }
            for key in keys {
                accesses_of_the_pass.entry(key).or_default().push(scope);
            }
        }
        if pass.kind == GraphPassKind::MipChainFill {
            run_the_mip_chain_fill(&accesses_of_the_pass, subresources)
                .map_err(|why| format!("{}: {why}", pass.name))?;
            continue;
        }
        check_how_the_targets_start(pass, &compiled.attachment_starts[place], subresources)
            .map_err(|why| format!("{}: {why}", pass.name))?;
        for (key, scopes) in &accesses_of_the_pass {
            for scope in scopes {
                check_one_access(&subresources[key], scope)
                    .map_err(|why| format!("{} at {key:?}: {why}", pass.name))?;
            }
        }
        for (key, scopes) in &accesses_of_the_pass {
            let subresource = subresources
                .get_mut(key)
                .expect("every subresource is tracked");
            for scope in scopes {
                record_one_access(subresource, scope);
            }
        }
        if let Some(scope) = compiled
            .rendering_scopes
            .iter()
            .find(|scope| scope.passes.contains(&place))
        {
            draw_a_pass_of(scope, place, pass, subresources);
        }
    }
    run_the_barriers(&compiled.closing_barriers, subresources)
        .map_err(|why| format!("closing: {why}"))?;
    check_the_graph_closed(graph, compiled, subresources)
}

/// What the reference knows of `level` of `layer` of `resource` as it enters.
fn entering(resource: &GraphResource, level: u32, layer: u32) -> ReferenceSubresource {
    let entry = resource.entry;
    let latest_write = match entry.last_write {
        LastWrite::Nothing | LastWrite::VisibleToEveryLaterCommand => None,
        LastWrite::In(written) if written.is_nothing() && entry.visible_to.is_nothing() => {
            Some(EarlierAccess::written_outside_every_queue())
        }
        LastWrite::In(written) if written.accesses.0 == 0 => {
            Some(EarlierAccess::visible_to(entry.visible_to))
        }
        LastWrite::In(written) => Some(EarlierAccess::written_in(written)),
    };
    ReferenceSubresource {
        layout: entry.layout,
        latest_write,
        reads_since: if entry.reads.is_nothing() {
            Vec::new()
        } else {
            vec![EarlierAccess::read_in(entry.reads.stages)]
        },
        holds_something: holds_something_as_it_enters(resource, level, layer),
        discarded_what_was_written: false,
        discarded_as_declared: false,
    }
}

/// Whether a pass may read what `level` of `layer` of `resource` holds as the
/// graph starts: only what something wrote, and never for one held for the
/// graph's passes alone, whatever an earlier graph left.
pub(super) fn holds_something_as_it_enters(
    resource: &GraphResource,
    level: u32,
    layer: u32,
) -> bool {
    resource.after_the_graph != AfterTheGraph::HeldForThePassesAlone
        && match &resource.written_before {
            SubresourcesWritten::AsTheirStateSays => !resource.entry.was_never_written(),
            SubresourcesWritten::Each(each) => each[(layer * resource.mip_levels + level) as usize],
        }
}

/// One barrier on one subresource: its source, destination and layouts.
type OneSubresourceBarrier = (
    SubresourceKey,
    StagesAndAccesses,
    StagesAndAccesses,
    Option<(VulkanLayout, VulkanLayout)>,
);

/// Run one batch of barriers.
fn run_the_barriers(
    batch: &GraphBarrierBatch,
    subresources: &mut BTreeMap<SubresourceKey, ReferenceSubresource>,
) -> Result<(), String> {
    let wide_stages = VulkanStage::ALL_COMMANDS.0 | VulkanStage::ALL_GRAPHICS.0;
    let wide_accesses = VulkanAccess::MEMORY_READ.0 | VulkanAccess::MEMORY_WRITE.0;
    let mut each_barrier: Vec<OneSubresourceBarrier> = Vec::new();
    for image in &batch.images {
        for layer in image.layers.clone() {
            for level in image.levels.clone() {
                each_barrier.push((
                    (image.image, level, layer),
                    image.src,
                    image.dst,
                    Some((image.old_layout, image.new_layout)),
                ));
            }
        }
    }
    for buffer in &batch.buffers {
        each_barrier.push(((buffer.buffer, 0, 0), buffer.src, buffer.dst, None));
    }
    let mut named_once = BTreeSet::new();
    for (key, src, dst, layouts) in each_barrier {
        if (src.stages.0 | dst.stages.0) & wide_stages != 0
            || (src.accesses.0 | dst.accesses.0) & wide_accesses != 0
        {
            return Err(format!(
                "the barrier at {key:?} waits on more than what it orders"
            ));
        }
        if !named_once.insert(key) {
            return Err(format!("two barriers of one batch name {key:?}"));
        }
        let subresource = subresources
            .get_mut(&key)
            .expect("every subresource is tracked");
        run_one_barrier(subresource, src, dst, layouts).map_err(|why| format!("{key:?}: {why}"))?;
    }
    Ok(())
}

fn run_one_barrier(
    subresource: &mut ReferenceSubresource,
    src: StagesAndAccesses,
    dst: StagesAndAccesses,
    layouts: Option<(VulkanLayout, VulkanLayout)>,
) -> Result<(), String> {
    let carry = |earlier: &mut EarlierAccess| {
        let directly = earlier.stages != 0 && earlier.stages & !src.stages.0 == 0;
        let chained = earlier.ordered_before & src.stages.0 != 0;
        let nothing_to_wait_on = earlier.stages == VulkanStage::NONE.0;
        if !(directly || chained || nothing_to_wait_on) {
            return false;
        }
        earlier.ordered_before |= dst.stages.0;
        if earlier.is_a_write() && directly && earlier.written & !src.accesses.0 == 0 {
            earlier.available = true;
        }
        if earlier.is_a_write() && earlier.available {
            earlier.visible_to.push((dst.stages.0, dst.accesses.0));
        }
        true
    };
    let write_carried = subresource.latest_write.as_mut().is_none_or(carry);
    let write_available = subresource
        .latest_write
        .as_ref()
        .is_none_or(|write| write.available);
    let reads_left_behind = subresource
        .reads_since
        .iter_mut()
        .map(carry)
        .filter(|carried| !carried)
        .count();
    let Some((old_layout, new_layout)) = layouts.filter(|(old, new)| old != new) else {
        return Ok(());
    };
    if !(write_carried && write_available && reads_left_behind == 0) {
        return Err(format!(
            "moving it from {old_layout:?} to {new_layout:?} races an earlier access"
        ));
    }
    if old_layout != VulkanLayout::UNDEFINED && old_layout != subresource.layout {
        return Err(format!(
            "the barrier moves it from {old_layout:?}, but it is in {:?}",
            subresource.layout
        ));
    }
    if old_layout == VulkanLayout::UNDEFINED && subresource.holds_something {
        subresource.discarded_what_was_written = true;
        subresource.holds_something = false;
    }
    subresource.layout = new_layout;
    subresource.latest_write = Some(EarlierAccess::visible_to(dst));
    subresource.reads_since.clear();
    Ok(())
}

/// Whether `scope` may run against `subresource` as it is.
fn check_one_access(subresource: &ReferenceSubresource, scope: &AccessScope) -> Result<(), String> {
    if let Some(layout) = scope.layout
        && layout != subresource.layout
    {
        return Err(format!(
            "it needs {layout:?} but is in {:?}",
            subresource.layout
        ));
    }
    let reads = scope.reads.accesses.0 != 0;
    let writes = scope.writes.accesses.0 != 0;
    if reads && subresource.discarded_what_was_written {
        return Err("it reads what a discard threw away".to_owned());
    }
    let stages = scope.reads.stages.0 | scope.writes.stages.0;
    if let Some(write) = &subresource.latest_write {
        if !write.ordered_before_all_of(stages) {
            return Err("it races the latest write".to_owned());
        }
        if reads && !write.visible_to_all_of(scope.reads.stages.0, scope.reads.accesses.0) {
            return Err("the latest write is not visible to its read".to_owned());
        }
        if writes && !write.available {
            return Err("the latest write was not made available before it writes".to_owned());
        }
    }
    if writes
        && let Some(read) = subresource
            .reads_since
            .iter()
            .find(|read| !read.ordered_before_all_of(scope.writes.stages.0))
    {
        return Err(format!(
            "it overwrites a read in stages {:#x} it is not ordered after",
            read.stages
        ));
    }
    Ok(())
}

fn record_one_access(subresource: &mut ReferenceSubresource, scope: &AccessScope) {
    if scope.writes.accesses.0 != 0 {
        subresource.latest_write = Some(EarlierAccess::written_in(scope.writes));
        subresource.reads_since.clear();
        subresource.holds_something = true;
        subresource.discarded_what_was_written = false;
        subresource.discarded_as_declared = false;
    } else {
        subresource
            .reads_since
            .push(EarlierAccess::read_in(scope.reads.stages));
    }
}

/// Run a mip-chain fill as its primitive records it: each level written by
/// a blit from the one above, then moved by a transfer barrier from the
/// destination layout to the source layout and read by the next blit.
fn run_the_mip_chain_fill(
    accesses_of_the_pass: &BTreeMap<SubresourceKey, Vec<AccessScope>>,
    subresources: &mut BTreeMap<SubresourceKey, ReferenceSubresource>,
) -> Result<(), String> {
    let mut deepest_level_of_each_layer: BTreeMap<(usize, u32), u32> = BTreeMap::new();
    for (resource, level, layer) in accesses_of_the_pass.keys() {
        let deepest = deepest_level_of_each_layer
            .entry((*resource, *layer))
            .or_default();
        *deepest = (*deepest).max(*level);
    }
    let transfer = VulkanStage::ALL_TRANSFER;
    let transfer_read = StagesAndAccesses::of(transfer, VulkanAccess::TRANSFER_READ);
    let transfer_write = StagesAndAccesses::of(transfer, VulkanAccess::TRANSFER_WRITE);
    let read = AccessScope {
        reads: transfer_read,
        writes: StagesAndAccesses::NOTHING,
        waits_in: transfer_read,
        layout: Some(VulkanLayout::TRANSFER_SRC_OPTIMAL),
        discards: false,
    };
    let write = AccessScope {
        reads: StagesAndAccesses::NOTHING,
        writes: transfer_write,
        waits_in: transfer_write,
        layout: Some(VulkanLayout::TRANSFER_DST_OPTIMAL),
        discards: true,
    };
    for ((resource, layer), deepest_level) in deepest_level_of_each_layer {
        for level in 1..=deepest_level {
            let above = (resource, level - 1, layer);
            let this = (resource, level, layer);
            check_one_access(&subresources[&above], &read)
                .map_err(|why| format!("level {} read: {why}", level - 1))?;
            check_one_access(&subresources[&this], &write)
                .map_err(|why| format!("level {level} write: {why}"))?;
            record_one_access(subresources.get_mut(&above).expect("tracked"), &read);
            let written = subresources.get_mut(&this).expect("tracked");
            record_one_access(written, &write);
            if level < deepest_level {
                run_one_barrier(
                    written,
                    transfer_write,
                    transfer_read,
                    Some((
                        VulkanLayout::TRANSFER_DST_OPTIMAL,
                        VulkanLayout::TRANSFER_SRC_OPTIMAL,
                    )),
                )
                .map_err(|why| format!("level {level} between blits: {why}"))?;
            }
        }
    }
    Ok(())
}

/// Whether each resource ends as what follows the graph reads it.
fn check_the_graph_closed(
    graph: &RenderGraphOfOneCompile,
    compiled: &CompiledRenderGraph,
    subresources: &BTreeMap<SubresourceKey, ReferenceSubresource>,
) -> Result<(), String> {
    for (index, resource) in graph.resources.iter().enumerate() {
        if !holds_or_was_touched_by(graph, compiled, index) {
            let said_written = !compiled.states_left[index].was_never_written();
            if resource.entry.was_never_written() && said_written {
                return Err(format!(
                    "{} is left as though written, and no pass touched it",
                    resource.name
                ));
            }
            continue;
        }
        let mine: Vec<&ReferenceSubresource> = subresources
            .range((index, 0, 0)..(index + 1, 0, 0))
            .map(|(_, subresource)| subresource)
            .collect();
        if resource.after_the_graph != AfterTheGraph::HeldForThePassesAlone
            && mine.iter().any(|subresource| {
                subresource.discarded_what_was_written
                    && !(subresource.discarded_as_declared
                        && resource.after_the_graph == AfterTheGraph::KeptAsLeft)
            })
        {
            return Err(format!(
                "{} ends holding nothing, and no pass declared it so",
                resource.name
            ));
        }
        let is_an_image = matches!(resource.key, GraphResourceKey::Image(_));
        match (resource.after_the_graph, is_an_image) {
            (
                AfterTheGraph::LeftForLaterReaders | AfterTheGraph::LeftInTheLayoutItEnteredIn,
                true,
            ) => {
                let layout = layout_later_readers_read_in(resource);
                let readers = where_a_later_reader_reads_an_image_in(layout);
                for subresource in mine {
                    if subresource.layout != layout {
                        return Err(format!(
                            "{} is left in {:?}, not {:?}",
                            resource.name, subresource.layout, layout
                        ));
                    }
                    if let Some(write) = &subresource.latest_write
                        && !write.visible_to_all_of(readers.stages.0, readers.accesses.0)
                    {
                        return Err(format!(
                            "{}'s writes are not visible to its readers",
                            resource.name
                        ));
                    }
                }
            }
            (AfterTheGraph::LeftForLaterReaders, false)
                if matches!(resource.key, GraphResourceKey::AccelerationStructure(_)) =>
            {
                if let Some(write) = &mine[0].latest_write
                    && !write.visible_to_all_of(
                        VulkanStage::COMPUTE_SHADER.0
                            | VulkanStage::RAY_TRACING_SHADER.0
                            | VulkanStage::ACCELERATION_STRUCTURE_BUILD.0,
                        VulkanAccess::ACCELERATION_STRUCTURE_READ.0,
                    )
                {
                    return Err(format!(
                        "{}'s build is not visible to the rays and builds after it",
                        resource.name
                    ));
                }
            }
            (AfterTheGraph::LeftForLaterReaders, false) => {
                if let Some(write) = &mine[0].latest_write
                    && !write.visible_to_all_of(
                        VulkanStage::VERTEX_INPUT.0
                            | VulkanStage::COMPUTE_SHADER.0
                            | VulkanStage::ALL_TRANSFER.0
                            | VulkanStage::HOST.0,
                        VulkanAccess::VERTEX_ATTRIBUTE_READ.0
                            | VulkanAccess::SHADER_STORAGE_READ.0
                            | VulkanAccess::TRANSFER_READ.0
                            | VulkanAccess::HOST_READ.0,
                    )
                {
                    return Err(format!(
                        "{}'s writes are not visible to its later readers",
                        resource.name
                    ));
                }
            }
            (_, true) => {
                if mine
                    .iter()
                    .any(|subresource| subresource.layout != mine[0].layout)
                {
                    return Err(format!("{} is left in more than one layout", resource.name));
                }
            }
            (_, false) => {}
        }
    }
    Ok(())
}

/// Whether, run in `order`, a pass of `graph` reads by transfer a
/// subresource nothing has written: what the compile refuses.
pub(super) fn reads_what_nothing_wrote(graph: &RenderGraphOfOneCompile, order: &[usize]) -> bool {
    let mut written: BTreeSet<SubresourceKey> = BTreeSet::new();
    for (index, resource) in graph.resources.iter().enumerate() {
        for layer in 0..resource.array_layers {
            for level in 0..resource.mip_levels {
                if holds_something_as_it_enters(resource, level, layer) {
                    written.insert((index, level, layer));
                }
            }
        }
    }
    for &pass_index in order {
        let pass = &graph.passes[pass_index];
        let named: Vec<(AccessScope, Vec<SubresourceKey>)> = pass
            .accesses
            .iter()
            .map(|access| subresources_named(graph, access))
            .collect();
        let is_an_image =
            |key: &SubresourceKey| matches!(graph.resources[key.0].key, GraphResourceKey::Image(_));
        if named.iter().any(|(scope, keys)| {
            scope.reads.accesses == VulkanAccess::TRANSFER_READ
                && keys
                    .iter()
                    .any(|key| is_an_image(key) && !written.contains(key))
        }) {
            return true;
        }
        for (scope, keys) in named {
            if scope.writes_anything() {
                written.extend(keys);
            }
        }
    }
    false
}

/// The targets of `pass`, each with how it starts and what it keeps.
pub(super) fn targets_named(pass: &PassOfTheGraph) -> Vec<(&GraphAccess, TargetLoad, TargetStore)> {
    pass.accesses
        .iter()
        .filter_map(|access| match access.kind {
            GraphAccessKind::ColorTarget { load, store }
            | GraphAccessKind::DepthTarget { load, store } => Some((access, load, store)),
            GraphAccessKind::DepthTargetOnlyTested => {
                Some((access, TargetLoad::Keep, TargetStore::Keep))
            }
            _ => None,
        })
        .collect()
}

/// The depth target `pass`, at `place` of the compiled order, only tests and
/// yet clears, nothing having written it: the clear is a write.
fn depth_only_tested_that_starts_cleared<'pass>(
    pass: &'pass PassOfTheGraph,
    compiled: &CompiledRenderGraph,
    place: usize,
) -> Option<&'pass GraphAccess> {
    targets_named(pass)
        .into_iter()
        .zip(&compiled.attachment_starts[place])
        .map(|((access, ..), start)| (access, start))
        .find(|(access, start)| {
            access.kind == GraphAccessKind::DepthTargetOnlyTested
                && **start == AttachmentStart::ClearedAsNeverWritten
        })
        .map(|(access, _)| access)
}

/// Whether `pass`, at `place` of the compiled order, writes `target`, one of
/// its targets.
fn writes_its_target(
    pass: &PassOfTheGraph,
    compiled: &CompiledRenderGraph,
    place: usize,
    target: &GraphAccess,
) -> bool {
    target.kind != GraphAccessKind::DepthTargetOnlyTested
        || depth_only_tested_that_starts_cleared(pass, compiled, place)
            .is_some_and(|cleared| std::ptr::eq(cleared, target))
}

/// The subresource a target draws into.
pub(super) fn subresource_drawn(target: &GraphAccess) -> SubresourceKey {
    (target.resource, target.levels.start, target.layers.start)
}

/// Whether every draw is in one rendering scope and nothing else is in any,
/// and each scope could be recorded: no barrier inside it, and every pass
/// after its first drawing over the same pixels of the same targets.
fn check_the_rendering_scopes(
    graph: &RenderGraphOfOneCompile,
    compiled: &CompiledRenderGraph,
) -> Result<(), String> {
    let mut scopes_holding = vec![0; compiled.order.len()];
    for scope in &compiled.rendering_scopes {
        let passes: Vec<&PassOfTheGraph> = compiled.order[scope.passes.clone()]
            .iter()
            .map(|pass| &graph.passes[*pass])
            .collect();
        let Some(first) = passes.first() else {
            return Err("a rendering scope holds no pass".to_owned());
        };
        let drawn = |pass: &PassOfTheGraph| -> Vec<(SubresourceKey, Option<u32>)> {
            targets_named(pass)
                .into_iter()
                .map(|(target, ..)| (subresource_drawn(target), target.volume_slice))
                .collect()
        };
        if scope.stores.len() != drawn(first).len() {
            return Err(format!(
                "{}'s scope stores other than its targets",
                first.name
            ));
        }
        for place in scope.passes.clone() {
            scopes_holding[place] += 1;
        }
        for (at, stored) in scope.stores.iter().enumerate() {
            let written_by: Vec<bool> = scope
                .passes
                .clone()
                .zip(&passes)
                .map(|(place, pass)| {
                    writes_its_target(pass, compiled, place, targets_named(pass)[at].0)
                })
                .collect();
            if (*stored == AttachmentStore::LeftAsItWas) == written_by.contains(&true) {
                return Err(format!(
                    "{}'s scope leaves target {at} as {stored:?}, and its passes write it {written_by:?}",
                    first.name
                ));
            }
            if !written_by[0] && written_by.contains(&true) {
                return Err(format!(
                    "a pass writes target {at} behind {}, whose barrier waited on no write",
                    first.name
                ));
            }
        }
        for (place, pass) in scope.passes.clone().zip(&passes).skip(1) {
            if compiled.barriers_before[place] != GraphBarrierBatch::default() {
                return Err(format!("{} has a barrier inside a scope", pass.name));
            }
            if pass.kind != first.kind || drawn(pass) != drawn(first) {
                return Err(format!("{} draws elsewhere than its scope", pass.name));
            }
            if targets_named(pass)
                .iter()
                .any(|(_, load, _)| *load != TargetLoad::Keep)
            {
                return Err(format!("{} starts a target inside a scope", pass.name));
            }
        }
    }
    for (place, &pass) in compiled.order.iter().enumerate() {
        let is_a_draw = matches!(graph.passes[pass].kind, GraphPassKind::Raster { .. });
        if scopes_holding[place] != usize::from(is_a_draw) {
            return Err(format!(
                "{} is in {} rendering scopes",
                graph.passes[pass].name, scopes_holding[place]
            ));
        }
    }
    Ok(())
}

/// Whether each target of `pass` starts as it declared: a kept one loaded
/// where something wrote it, and cleared where nothing did.
fn check_how_the_targets_start(
    pass: &PassOfTheGraph,
    starts: &[AttachmentStart],
    subresources: &BTreeMap<SubresourceKey, ReferenceSubresource>,
) -> Result<(), String> {
    let expected: Vec<AttachmentStart> = targets_named(pass)
        .into_iter()
        .map(|(target, load, _)| match load {
            TargetLoad::Clear => AttachmentStart::ClearedToItsValue,
            TargetLoad::DontCare => AttachmentStart::NotCaredFor,
            TargetLoad::Keep if subresources[&subresource_drawn(target)].holds_something => {
                AttachmentStart::Loaded
            }
            TargetLoad::Keep => AttachmentStart::ClearedAsNeverWritten,
        })
        .collect();
    if starts != expected {
        return Err(format!("its targets start {starts:?}, not {expected:?}"));
    }
    Ok(())
}

/// What drawing `pass`, at `place` of `scope`, leaves its targets as: ready
/// for the scope's next draw, which runs after it in rasterization order, or
/// past its last, gone where the scope does not store them.
fn draw_a_pass_of(
    scope: &RenderingScope,
    place: usize,
    pass: &PassOfTheGraph,
    subresources: &mut BTreeMap<SubresourceKey, ReferenceSubresource>,
) {
    let is_the_last = place + 1 == scope.passes.end;
    for ((target, _, declared), stored) in targets_named(pass).into_iter().zip(&scope.stores) {
        let subresource = subresources
            .get_mut(&subresource_drawn(target))
            .expect("every subresource is tracked");
        if !is_the_last {
            let its_stages = match target.kind {
                GraphAccessKind::ColorTarget { .. } => VulkanStage::COLOR_ATTACHMENT_OUTPUT.0,
                _ => FRAGMENT_TESTS.0,
            };
            // A read here is in rasterization order before the next draw.
            if let Some(read) = subresource.reads_since.last_mut() {
                read.ordered_before |= its_stages;
            }
            let Some(write) = subresource
                .latest_write
                .as_mut()
                .filter(|write| write.stages & its_stages != 0 && !write.available)
            else {
                continue;
            };
            write.available = true;
            write.ordered_before |= write.stages;
            write.visible_to.push((
                write.stages,
                VulkanAccess::COLOR_ATTACHMENT_READ.0
                    | VulkanAccess::COLOR_ATTACHMENT_WRITE.0
                    | VulkanAccess::DEPTH_STENCIL_ATTACHMENT_READ.0
                    | VulkanAccess::DEPTH_STENCIL_ATTACHMENT_WRITE.0,
            ));
        } else if *stored == AttachmentStore::NotStored {
            subresource.holds_something = false;
            subresource.discarded_what_was_written = true;
            subresource.discarded_as_declared = declared == TargetStore::Discard;
        }
    }
}
