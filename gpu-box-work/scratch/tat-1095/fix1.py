# fast.py <tree>: EXPERIMENT: one state per whole image while every access covers it whole
import sys
R=sys.argv[1].rstrip('/')+'/runtime/streamlib-engine/src/core/context/gpu_context/render_graph_compile/'
def E(p,*prs):
    s=open(p).read()
    for a,b in prs:
        assert s.count(a)==1,(p,s.count(a),a); s=s.replace(a,b)
    open(p,'w').write(s)
def cut(p,start,end,new):
    s=open(p).read(); assert s.count(start)==1,(start,s.count(start)); i=s.index(start); j=s.index(end,i); open(p,'w').write(s[:i]+new+s[j:])
M=R+'mod.rs'
E(M,
 ('mod scope_of_an_access;\nmod subresource_states;','mod scope_of_an_access;\nmod state_of_each_resource;\nmod subresource_states;\nmod what_a_pass_needs;'),
 ('use std::collections::{BTreeMap, btree_map::Entry};\n',''),
 ('pub(crate) use subresource_states::{BarrierNeeded, SubresourceState};','use state_of_each_resource::StateOfOneResource;\npub(crate) use subresource_states::{BarrierNeeded, SubresourceState};\nuse what_a_pass_needs::{NeedsOfOneResource, what_each_resource_needs};'))
cut(M,'    let mut states: Vec<Vec<SubresourceState>> = graph\n','    let mut touched = vec!','''    let mut states: Vec<StateOfOneResource> = graph
        .resources
        .iter()
        .map(StateOfOneResource::as_it_enters)
        .collect();
''')
cut(M,'        refuse_what_nothing_wrote(graph, pass, &written)','        if pass.kind == GraphPassKind::MipChainFill','''        refuse_what_nothing_wrote(graph, pass, &states).map_err(refused)?;
        attachment_starts.push(how_each_target_starts(graph, pass, &states));
        let mut batch = BarrierBatchBeingPlanned::default();
        for (resource_index, needs) in what_each_resource_needs(graph, pass).map_err(refused)? {
            let resource = &graph.resources[resource_index];
            touched[resource_index] = true;
            let state = &mut states[resource_index];
            match needs {
                NeedsOfOneResource::OfTheWhole(scope) => {
                    state.access_the_whole(resource, &scope, &mut batch);
                }
                NeedsOfOneResource::OfEachSubresource(scopes) => {
                    for ((layer, level), scope) in &scopes {
                        state.access_one_subresource(resource, (*layer, *level), scope, &mut batch);
                    }
                }
            }
        }
''')
cut(M,'    let states_left = states\n','    Ok(CompiledRenderGraph {','''    let states_left = states
        .iter()
        .map(StateOfOneResource::standing_for_every_subresource)
        .collect();
''')
cut(M,'/// Add `barrier` for `level` of `layer`','/// Refuse a copy or a mip-chain fill','')
E(M,('    written: &[Vec<bool>],\n) -> Result','    states: &[StateOfOneResource],\n) -> Result'),
 ('        if !written[access.resource].contains(&true) {','        if !states[access.resource].holds_anything_written() {'),
 ('/// which `written` says anything wrote','/// which `states` says anything wrote'),
 ('/// How each target of `pass` starts, as `written` finds it','/// How each target of `pass` starts, as `states` finds it'),
 ('    written: &[Vec<bool>],\n) -> Vec<AttachmentStart>','    states: &[StateOfOneResource],\n) -> Vec<AttachmentStart>'),
 ('                    if !written[access.resource][index] {','                    if !states[access.resource].was_written_at(index) {'),
 ('    states: &mut [Vec<SubresourceState>],\n) {','    states: &mut [StateOfOneResource],\n) {'),
 ('''                states[access.resource][resource.subresource_index(level, layer)] =
                    SubresourceState {
                        reads: transfer_read,
                        ..SubresourceState::visible_to(
                            VulkanLayout::TRANSFER_SRC_OPTIMAL,
                            transfer_read,
                        )
                    };
''','''                states[access.resource].leave_one_subresource_in(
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
'''),
 ('    states: &mut [Vec<SubresourceState>],\n) -> BarrierBatch','    states: &mut [StateOfOneResource],\n) -> BarrierBatch'),
 ('        let subresource_states = &mut states[index];\n','        let state = &mut states[index];\n'),
 ('''            (AfterTheGraph::KeptAsLeft, true)
                if subresource_states
                    .iter()
                    .any(|state| state.layout != subresource_states[0].layout) =>
            {
''','''            (AfterTheGraph::KeptAsLeft, true) if state.is_in_more_than_one_layout() => {
'''))
cut(M,'        for layer in 0..resource.array_layers {\n            for level in 0..resource.mip_levels {','    }\n    batch.planned()','''        // A later reader reads without telling the graph, so its read is
        // counted here for the next write to wait on.
        state.access_the_whole(resource, &closing_access, &mut batch);
''')
L='// Copyright (c) 2025 Tatolab LLC\n// SPDX-License-Identifier: GPL-3.0-only\n\n'
open(R+'what_a_pass_needs.rs','w').write(L+'''//! What the accesses of one pass need of each resource together: once for a
//! whole resource where every one of them covers all of it, else of each
//! level and layer they name.

use std::collections::{BTreeMap, btree_map::Entry};

use super::scope_of_an_access::AccessScope;
use super::{GraphAccess, GraphResource, PassOfTheGraph, RenderGraphOfOneCompile};

/// What one pass needs of one resource.
pub(super) enum NeedsOfOneResource {
    /// Of every level and layer alike.
    OfTheWhole(AccessScope),
    /// Of just these subresources, each by its layer and level.
    OfEachSubresource(BTreeMap<(u32, u32), AccessScope>),
}

/// Each resource `pass` names, in rising order of its place among the
/// graph's, with what the pass's accesses need of it together; refused where
/// two of them need one subresource in two layouts, and where one names an
/// image as a buffer or a buffer as an image.
pub(super) fn what_each_resource_needs(
    graph: &RenderGraphOfOneCompile,
    pass: &PassOfTheGraph,
) -> Result<Vec<(usize, NeedsOfOneResource)>, String> {
    let mut needs: Vec<(usize, NeedsOfOneResource)> = Vec::with_capacity(pass.accesses.len());
    for access in &pass.accesses {
        let resource = &graph.resources[access.resource];
        let scope = access.scope_over(resource);
        refuse_an_image_named_as_a_buffer_or_a_buffer_as_an_image(resource, &scope)?;
        match needs.iter_mut().find(|(named, _)| *named == access.resource) {
            None => needs.push((access.resource, needs_of_one_access(access, resource, scope))),
            Some((_, NeedsOfOneResource::OfTheWhole(earlier)))
                if access.covers_the_whole_of(resource) =>
            {
                *earlier = both_in_one_layout(resource, (0, 0), earlier, scope)?;
            }
            Some((_, earlier)) => add_to_each_subresource(earlier, access, resource, scope)?,
        }
    }
    needs.sort_unstable_by_key(|(resource, _)| *resource);
    Ok(needs)
}

fn needs_of_one_access(
    access: &GraphAccess,
    resource: &GraphResource,
    scope: AccessScope,
) -> NeedsOfOneResource {
    if access.covers_the_whole_of(resource) {
        NeedsOfOneResource::OfTheWhole(scope)
    } else {
        NeedsOfOneResource::OfEachSubresource(
            access
                .subresources_of(resource)
                .map(|subresource| (subresource, scope))
                .collect(),
        )
    }
}

/// Add `scope` to what `earlier` needs of each subresource `access` names,
/// told apart from here on where `earlier` needed the whole alike.
fn add_to_each_subresource(
    earlier: &mut NeedsOfOneResource,
    access: &GraphAccess,
    resource: &GraphResource,
    scope: AccessScope,
) -> Result<(), String> {
    let mut scopes = match earlier {
        NeedsOfOneResource::OfTheWhole(whole) => resource
            .every_subresource()
            .map(|subresource| (subresource, *whole))
            .collect(),
        NeedsOfOneResource::OfEachSubresource(scopes) => std::mem::take(scopes),
    };
    for subresource in access.subresources_of(resource) {
        match scopes.entry(subresource) {
            Entry::Vacant(first) => {
                first.insert(scope);
            }
            Entry::Occupied(mut noted) => {
                let together = both_in_one_layout(resource, subresource, noted.get(), scope)?;
                noted.insert(together);
            }
        }
    }
    *earlier = NeedsOfOneResource::OfEachSubresource(scopes);
    Ok(())
}

/// What `earlier` and `scope` need together of the `(layer, level)`
/// `subresource` of `resource`; refused where they need it in two layouts.
fn both_in_one_layout(
    resource: &GraphResource,
    (layer, level): (u32, u32),
    earlier: &AccessScope,
    scope: AccessScope,
) -> Result<AccessScope, String> {
    if earlier.layout != scope.layout {
        return Err(format!(
            "level {level} of layer {layer} of {:?} is named in two layouts",
            resource.name
        ));
    }
    Ok(earlier.together_with(scope))
}

fn refuse_an_image_named_as_a_buffer_or_a_buffer_as_an_image(
    resource: &GraphResource,
    scope: &AccessScope,
) -> Result<(), String> {
    if resource.is_an_image() == scope.layout.is_some() {
        return Ok(());
    }
    let (is, named_as) = if resource.is_an_image() {
        ("an image", "a buffer")
    } else {
        ("a buffer", "an image")
    };
    Err(format!(
        "{:?} is {is}, and the pass names it as {named_as}",
        resource.name
    ))
}
''')
open(R+'state_of_each_resource.rs','w').write(L+'''//! What the passes so far left one resource in: once for the whole of it
//! while its levels and layers are all alike, and of each once a pass
//! reaches only some of them.

use super::barrier_planning::{BarrierBatchBeingPlanned, OneTransition};
use super::scope_of_an_access::AccessScope;
use super::{BarrierNeeded, GraphResource, GraphResourceKey, SubresourceState};

/// What the passes so far left one subresource in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct StateOfOneSubresource {
    state: SubresourceState,
    /// Kept beside the state: a read moves a layout and writes nothing.
    written: bool,
}

impl StateOfOneSubresource {
    /// Take the barrier `scope` needs, and leave it as the access does.
    fn accessed_by(&mut self, scope: &AccessScope) -> Option<BarrierNeeded> {
        self.written |= scope.writes_anything();
        let barrier = self.state.barrier_before(scope);
        self.state.after(scope, barrier.as_ref());
        barrier
    }
}

/// What the passes so far left one resource in.
pub(super) enum StateOfOneResource {
    AlikeThroughout(StateOfOneSubresource),
    /// By [`GraphResource::subresource_index`].
    OfEachSubresource(Vec<StateOfOneSubresource>),
}

impl StateOfOneResource {
    pub(super) fn as_it_enters(resource: &GraphResource) -> Self {
        Self::AlikeThroughout(StateOfOneSubresource {
            state: resource.entry,
            written: !resource.entry.was_never_written(),
        })
    }

    fn each(&self) -> &[StateOfOneSubresource] {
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
    ) -> &mut StateOfOneSubresource {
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
                    add_for_the_whole(batch, resource, &barrier);
                }
            }
            Self::OfEachSubresource(each) => {
                for (layer, level) in resource.every_subresource() {
                    let state = &mut each[resource.subresource_index(level, layer)];
                    if let Some(barrier) = state.accessed_by(scope) {
                        add_for_one_subresource(batch, resource, (layer, level), &barrier);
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
            add_for_one_subresource(batch, resource, subresource, &barrier);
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

    /// Whether anything wrote the subresource at `index`, by
    /// [`GraphResource::subresource_index`].
    pub(super) fn was_written_at(&self, index: usize) -> bool {
        match self {
            Self::AlikeThroughout(alike) => alike.written,
            Self::OfEachSubresource(each) => each[index].written,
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

fn add_for_the_whole(
    batch: &mut BarrierBatchBeingPlanned,
    resource: &GraphResource,
    barrier: &BarrierNeeded,
) {
    match transition_of(resource, barrier) {
        Some(transition) => batch.add_whole_image(
            transition,
            0..resource.mip_levels,
            0..resource.array_layers,
        ),
        None => add_for_a_buffer(batch, resource, barrier),
    }
}

fn add_for_one_subresource(
    batch: &mut BarrierBatchBeingPlanned,
    resource: &GraphResource,
    subresource: (u32, u32),
    barrier: &BarrierNeeded,
) {
    match transition_of(resource, barrier) {
        Some(transition) => batch.add_image_subresource(transition, subresource),
        None => add_for_a_buffer(batch, resource, barrier),
    }
}

/// `barrier` as a transition of `resource`'s image; `None` for a buffer.
fn transition_of(resource: &GraphResource, barrier: &BarrierNeeded) -> Option<OneTransition> {
    let GraphResourceKey::Image(image) = resource.key else {
        return None;
    };
    Some(OneTransition {
        image,
        aspect: resource.aspect,
        src: barrier.src,
        dst: barrier.dst,
        layouts: barrier.layouts?,
    })
}

fn add_for_a_buffer(
    batch: &mut BarrierBatchBeingPlanned,
    resource: &GraphResource,
    barrier: &BarrierNeeded,
) {
    match resource.key {
        GraphResourceKey::Buffer(buffer) => batch.add_buffer(buffer, barrier),
        GraphResourceKey::Image(image) => debug_assert!(
            false,
            "a barrier over image {image} with no layout, refused before any is planned"
        ),
    }
}
''')
E(M,('    fn subresource_index(&self, level: u32, layer: u32) -> usize {\n        (layer * self.mip_levels + level) as usize\n    }\n','''    fn subresource_index(&self, level: u32, layer: u32) -> usize {
        (layer * self.mip_levels + level) as usize
    }

    /// Each layer and level, layer by layer.
    fn every_subresource(&self) -> impl Iterator<Item = (u32, u32)> + use<> {
        let mip_levels = self.mip_levels;
        (0..self.array_layers).flat_map(move |layer| (0..mip_levels).map(move |level| (layer, level)))
    }
'''),
 ('    /// Each layer and level of `resource` the access names, layer by layer;','''    /// Whether the access names every level and layer of `resource`, as every
    /// access of a buffer does.
    fn covers_the_whole_of(&self, resource: &GraphResource) -> bool {
        !resource.is_an_image()
            || (self.levels == (0..resource.mip_levels) && self.layers == (0..resource.array_layers))
    }

    /// Each layer and level of `resource` the access names, layer by layer;'''))
B=R+'barrier_planning.rs'
E(B,('''    /// Each transition, with the layer and level of every subresource it
    /// covers in rising order.
    image_transitions: Vec<(OneTransition, Vec<(u32, u32)>)>,
''','''    image_transitions: Vec<(OneTransition, SubresourcesCovered)>,
'''),
('''/// The barriers one batch gathers as''','''/// The subresources of its image one transition covers.
enum SubresourcesCovered {
    /// Every one, as these levels of these layers.
    Whole {
        levels: Range<u32>,
        layers: Range<u32>,
    },
    /// Each by its layer and level, in rising order.
    Each(Vec<(u32, u32)>),
}

/// The barriers one batch gathers as'''),
('''        match self
            .image_transitions
            .iter_mut()
            .find(|(planned, _)| *planned == transition)
        {
            Some((_, subresources)) => subresources.push(subresource),
            None => self.image_transitions.push((transition, vec![subresource])),
        }
    }
''','''        for (planned, covered) in &mut self.image_transitions {
            if let SubresourcesCovered::Each(subresources) = covered
                && *planned == transition
            {
                subresources.push(subresource);
                return;
            }
        }
        self.image_transitions
            .push((transition, SubresourcesCovered::Each(vec![subresource])));
    }

    /// Add `transition` for the whole of its image, which is `levels` of
    /// `layers`, and which the batch adds nothing else for.
    pub(crate) fn add_whole_image(
        &mut self,
        transition: OneTransition,
        levels: Range<u32>,
        layers: Range<u32>,
    ) {
        self.image_transitions
            .push((transition, SubresourcesCovered::Whole { levels, layers }));
    }
'''),
('''        for (transition, subresources) in self.image_transitions {
            for (levels, layers) in ranges_covering(&subresources) {
''','''        for (transition, covered) in self.image_transitions {
            let ranges = match covered {
                SubresourcesCovered::Whole { levels, layers } => vec![(levels, layers)],
                SubresourcesCovered::Each(subresources) => ranges_covering(&subresources),
            };
            for (levels, layers) in ranges {
'''))
E(R+'subresource_states.rs',
('    pub(crate) fn standing_for_every_one_of(states: &[Self]) -> Self {\n        let Some((first, rest)) = states.split_first() else {\n            return Self::never_written();\n        };\n        rest.iter().fold(*first, |merged, state| Self {',
 '    pub(crate) fn standing_for_every_one_of(states: impl IntoIterator<Item = Self>) -> Self {\n        let mut states = states.into_iter();\n        let Some(first) = states.next() else {\n            return Self::never_written();\n        };\n        states.fold(first, |merged, state| Self {'))

T=R+'tests/every_topological_order_tests.rs'
open(T,'a').write('''
/// `pass` sampling again, where it samples an image whole: the whole of it in
/// another stage, or one level of one layer of it, up to three times over.
fn with_samples_repeated(
    random: &mut Xorshift,
    resources: &[GraphResource],
    mut pass: PassOfTheGraph,
) -> PassOfTheGraph {
    let Some(sampled) = pass
        .accesses
        .first()
        .filter(|access| access.kind == GraphAccessKind::SampledRead)
        .cloned()
    else {
        return pass;
    };
    let resource = &resources[sampled.resource];
    for _ in 0..random.below(4) {
        let again = if random.one_in(2) {
            GraphAccess {
                shader_stages: random.pick(&[VulkanStage::VERTEX_SHADER, sampled.shader_stages]),
                ..sampled.clone()
            }
        } else {
            let level = random.below(u64::from(resource.mip_levels)) as u32;
            let layer = random.below(u64::from(resource.array_layers)) as u32;
            GraphAccess {
                levels: level..level + 1,
                layers: layer..layer + 1,
                ..sampled.clone()
            }
        };
        pass.accesses.insert(random.below(2) as usize, again);
    }
    pass
}

/// `graph` with every access of several levels or layers made one access of
/// each, but for the mip-chain fills, whose source and levels filled are read
/// off their two accesses.
fn naming_each_subresource_apart(graph: &RenderGraphOfOneCompile) -> RenderGraphOfOneCompile {
    let mut apart = graph.clone();
    for pass in &mut apart.passes {
        if pass.kind == GraphPassKind::MipChainFill {
            continue;
        }
        pass.accesses = pass
            .accesses
            .iter()
            .flat_map(|access| {
                access
                    .subresources_of(&graph.resources[access.resource])
                    .map(|(layer, level)| GraphAccess {
                        levels: level..level + 1,
                        layers: layer..layer + 1,
                        ..access.clone()
                    })
            })
            .collect();
    }
    apart
}

/// Whether a pass of `graph` samples the whole of an image of more than one
/// level or layer, and part of it again.
fn samples_an_image_whole_and_in_part(graph: &RenderGraphOfOneCompile) -> bool {
    graph.passes.iter().any(|pass| {
        let names = |access: &GraphAccess| {
            access
                .subresources_of(&graph.resources[access.resource])
                .count()
        };
        pass.accesses.iter().any(|whole| {
            pass.accesses.iter().any(|part| {
                (whole.resource, whole.kind) == (part.resource, part.kind)
                    && names(whole) == graph.resources[whole.resource].subresource_count()
                    && names(part) < names(whole)
            })
        })
    })
}

/// An image's state is kept once while its passes name all of it, and the
/// plan is the one keeping it for every level and layer makes.
#[test]
fn an_image_named_whole_compiles_as_one_named_level_by_level_does() {
    let mut random = Xorshift(0x2545_f491_4f6c_dd1d);
    let mut graphs_compiled = 0;
    let mut graphs_mixing_whole_and_part = 0;
    for graph_number in 0..4000 {
        let resources = random_resources(&mut random);
        let passes = (0..2 + random.below(6) as usize)
            .map(|number| {
                let pass = random_pass(&mut random, &resources, number);
                with_samples_repeated(&mut random, &resources, pass)
            })
            .collect();
        let graph = RenderGraphOfOneCompile { resources, passes };

        let compiled = compile_the_render_graph(&graph);

        assert_eq!(
            compiled,
            compile_the_render_graph(&naming_each_subresource_apart(&graph)),
            "graph {graph_number} compiles otherwise named level by level\\n{graph:#?}"
        );
        let Ok(compiled) = compiled else {
            continue;
        };
        if let Err(why) = check_against_the_reference(&graph, &compiled) {
            panic!("graph {graph_number} is unsound: {why}\\n{graph:#?}\\n{compiled:#?}");
        }
        graphs_compiled += 1;
        graphs_mixing_whole_and_part += usize::from(samples_an_image_whole_and_in_part(&graph));
    }
    assert!(
        graphs_compiled > 2000 && graphs_mixing_whole_and_part > 500,
        "only {graphs_compiled} graphs compiled, {graphs_mixing_whole_and_part} of them naming an \\
         image whole and in part"
    );
}
''')
