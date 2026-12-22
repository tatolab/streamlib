import re
C='render_graph_compile/'
def hunks(p,pick):
    s=open(p).read(); n=0
    def f(m):
        nonlocal n; r=pick(n,m.group(1),m.group(2)); n+=1; return r
    s=re.sub(r'<<<<<<< [^\n]*\n(.*?)=======\n(.*?)>>>>>>> [^\n]*\n',f,s,flags=re.S); return s
def R(s,*prs):
    for a,b in prs:
        assert s.count(a)==1,(s.count(a),a); s=s.replace(a,b)
    return s
p='pass_lowering/accesses_of_a_lowered_pass.rs'
s=hunks(p,lambda n,a,b:a)
s=R(s,('            leaves_texels_alone: a_draw_leaves_texels_alone(access, resource, &pass.kind),\n','''            leaves_texels_alone: a_draw_leaves_texels_alone(access, resource, &pass.kind),
            volume_slice: the_volume_slice_drawn(access, resource),
            of_a_transient: matches!(
                bound.list().resources().get(access.resource),
                Some(DeclaredResource::Transient(_))
            ),
''')); open(p,'w').write(s)
p='render_graph_of_the_lowered_passes.rs'
s=hunks(p,lambda n,a,b:b).replace('access.surface_id.clone()','access.surface_id().to_owned()'); open(p,'w').write(s)
open(C+'kept_for_each_subresource.rs','w').write('''// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A value kept for each level and layer of one resource: once for the whole
//! of it while they are all alike, and for each once a pass reaches only some
//! of them.

use super::GraphResource;

/// What of its resource an access reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reached {
    TheWhole,
    /// By its layer and level.
    OneSubresource((u32, u32)),
}

impl Reached {
    pub(super) fn overlaps(self, other: Self) -> bool {
        self == other || self == Self::TheWhole || other == Self::TheWhole
    }
}

pub(super) enum KeptForEachSubresource<T> {
    AlikeThroughout(T),
    /// By [`GraphResource::subresource_index`].
    ToldApart(Vec<T>),
}

impl<T: Copy + PartialEq> KeptForEachSubresource<T> {
    /// Every value kept, one standing for all where they are alike.
    pub(super) fn each(&self) -> &[T] {
        match self {
            Self::AlikeThroughout(alike) => std::slice::from_ref(alike),
            Self::ToldApart(each) => each,
        }
    }

    /// Every value kept for what is `reached` of `resource`.
    pub(super) fn over(&self, resource: &GraphResource, reached: Reached) -> &[T] {
        match (self, reached) {
            (Self::ToldApart(each), Reached::OneSubresource((layer, level))) => {
                std::slice::from_ref(&each[resource.subresource_index(level, layer)])
            }
            _ => self.each(),
        }
    }

    /// `change` each value kept for what is `reached` of `resource`, told
    /// which part of it the value stands for.
    pub(super) fn change_over(
        &mut self,
        resource: &GraphResource,
        reached: Reached,
        mut change: impl FnMut(Reached, &mut T),
    ) {
        if let (Self::AlikeThroughout(alike), Reached::OneSubresource(_)) = (&*self, reached)
            && resource.subresource_count() > 1
        {
            *self = Self::ToldApart(vec![*alike; resource.subresource_count()]);
        }
        match (&mut *self, reached) {
            (Self::AlikeThroughout(alike), _) => change(reached, alike),
            (Self::ToldApart(each), Reached::OneSubresource((layer, level))) => {
                change(reached, &mut each[resource.subresource_index(level, layer)]);
            }
            (Self::ToldApart(each), Reached::TheWhole) => {
                for (layer, level) in resource.every_subresource() {
                    let one = Reached::OneSubresource((layer, level));
                    change(one, &mut each[resource.subresource_index(level, layer)]);
                }
                if let [first, rest @ ..] = each.as_slice()
                    && rest.iter().all(|kept| kept == first)
                {
                    *self = Self::AlikeThroughout(*first);
                }
            }
        }
    }
}
''')
p=C+'state_of_each_resource.rs'; s=open(p).read()
i=s.index('/// What of its resource one barrier covers.'); j=s.index('/// Add `barrier`, over what `reached`')
s=s[:i]+'''/// What the passes so far left one resource in.
pub(super) struct StateOfOneResource(KeptForEachSubresource<SubresourceStateAndWhetherWritten>);

impl StateOfOneResource {
    pub(super) fn as_it_enters(resource: &GraphResource) -> Self {
        Self(KeptForEachSubresource::AlikeThroughout(
            SubresourceStateAndWhetherWritten {
                state: resource.entry,
                written: resource.holds_something_as_it_enters(),
            },
        ))
    }

    /// Add to `batch` the barriers `scope`, an access of what is `reached` of
    /// `resource`, needs, and leave it as the access does.
    pub(super) fn access(
        &mut self,
        resource: &GraphResource,
        reached: Reached,
        scope: &AccessScope,
        batch: &mut BarrierBatchBeingPlanned,
    ) {
        self.0.change_over(resource, reached, |reached, kept| {
            if let Some(barrier) = kept.accessed_by(scope) {
                add_to_the_batch(batch, resource, reached, &barrier);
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

    pub(super) fn holds_anything_written(&self) -> bool {
        self.0.each().iter().any(|kept| kept.written)
    }

    /// Whether anything wrote the `(layer, level)` `subresource` of `resource`.
    pub(super) fn was_written_at(
        &self,
        resource: &GraphResource,
        subresource: (u32, u32),
    ) -> bool {
        self.0
            .over(resource, Reached::OneSubresource(subresource))
            .iter()
            .any(|kept| kept.written)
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

'''+s[j:]
s=R(s,('''//! What the passes so far left one resource in: once for the whole of it
//! while its levels and layers are all alike, and of each once a pass
//! reaches only some of them.
''','''//! What the passes so far left one resource in.
'''),('use super::scope_of_an_access::AccessScope;','use super::kept_for_each_subresource::{KeptForEachSubresource, Reached};\nuse super::scope_of_an_access::AccessScope;'),
('pub(super) struct SubresourceStateAndWhetherWritten','struct SubresourceStateAndWhetherWritten'))
open(p,'w').write(s)
p=C+'what_a_pass_needs.rs'; s=open(p).read()
s=R(s,('use super::scope_of_an_access::AccessScope;','use super::kept_for_each_subresource::Reached;\nuse super::scope_of_an_access::AccessScope;'),
('''/// What one pass needs of one resource.
''','''/// What one pass needs of each resource it names, in rising order of the
/// resource's place among the graph's.
pub(super) struct NeedsOfAPass(Vec<(usize, NeedsOfOneResource)>);

impl NeedsOfAPass {
    /// Each resource by its place among the graph's, what the pass reaches of
    /// it, and what it needs there.
    pub(super) fn each(&self) -> impl Iterator<Item = (usize, Reached, &AccessScope)> {
        self.0.iter().flat_map(|(resource, needs)| {
            needs
                .each()
                .map(move |(reached, scope)| (*resource, reached, scope))
        })
    }

    /// Whether neither this pass nor the one needing `other` writes a
    /// subresource the other names, so that they may run in either order.
    pub(super) fn may_run_in_either_order_with(&self, other: &Self) -> bool {
        self.0.iter().all(|(resource, needs)| {
            let Ok(place) = other.0.binary_search_by_key(resource, |(named, _)| *named) else {
                return true;
            };
            needs.each().all(|(reached, scope)| {
                other.0[place].1.each().all(|(reached_too, scope_too)| {
                    !reached.overlaps(reached_too)
                        || !(scope.writes_anything() || scope_too.writes_anything())
                })
            })
        })
    }
}

/// What one pass needs of one resource.
'''),('pub(super) enum NeedsOfOneResource','enum NeedsOfOneResource'),
('''/// Each resource `pass` names, in rising order of its place among the
/// graph's, with what the pass's accesses need of it together; refused where''','''impl NeedsOfOneResource {
    fn each(&self) -> impl Iterator<Item = (Reached, &AccessScope)> {
        let (whole, parts) = match self {
            Self::OfTheWhole(scope) => (Some((Reached::TheWhole, scope)), None),
            Self::OfEachSubresource(scopes) => (None, Some(scopes)),
        };
        whole
            .into_iter()
            .chain(parts.into_iter().flatten().map(|(subresource, scope)| {
                (Reached::OneSubresource(*subresource), scope)
            }))
    }
}

/// What the accesses of `pass` need of each resource together; refused where'''),
('pub(super) fn what_each_resource_needs','pub(super) fn what_the_pass_needs'),
(') -> Result<Vec<(usize, NeedsOfOneResource)>, String> {',') -> Result<NeedsOfAPass, String> {'),('    Ok(needs)\n','    Ok(NeedsOfAPass(needs))\n'))
open(p,'w').write(s)
p=C+'rendering_scopes.rs'; s=open(p).read()
i=s.index('/// Whether two passes needing `one`'); j=s.index('/// Set what each of `scopes`'); s=s[:i]+s[j:]
s=R(s,('    GraphAccess, GraphAccessKind, GraphPassKind, NeedsOfAPass, PassOfTheGraph,\n    RenderGraphOfOneCompile, TargetLoad, TargetStore,\n};','    GraphAccess, GraphAccessKind, GraphPassKind, PassOfTheGraph, RenderGraphOfOneCompile,\n    TargetLoad, TargetStore,\n};'),('use super::what_is_read_after::','use super::what_a_pass_needs::NeedsOfAPass;\nuse super::what_is_read_after::'))
open(p,'w').write(s)
p=C+'what_is_read_after.rs'; s=open(p).read()
s=R(s,('use super::{AfterTheGraph, GraphAccess, NeedsOfAPass, RenderGraphOfOneCompile};','use super::kept_for_each_subresource::{KeptForEachSubresource, Reached};\nuse super::what_a_pass_needs::NeedsOfAPass;\nuse super::{AfterTheGraph, GraphAccess, RenderGraphOfOneCompile};'),
('    /// By the resource\'s place among the graph\'s, then its subresource index.\n    of_each_subresource: Vec<Vec<ReadAfter>>','    /// By the resource\'s place among the graph\'s.\n    of_each_resource: Vec<KeptForEachSubresource<ReadAfter>>'),
('            of_each_subresource: graph','            of_each_resource: graph'),
('                    let read_after = match resource.after_the_graph {','                    KeptForEachSubresource::AlikeThroughout(match resource.after_the_graph {'),
('                    };\n                    vec![read_after; resource.subresource_count()]\n','                    })\n'))
i=s.index('        let resource = &self.graph.resources[access.resource];\n        access'); j=s.index('    /// Stand before the pass')
s=s[:i]+'''        let resource = &self.graph.resources[access.resource];
        let read_after = &self.of_each_resource[access.resource];
        if access.covers_the_whole_of(resource) {
            return most_of(read_after.each());
        }
        access
            .subresources_of(resource)
            .map(|subresource| {
                most_of(read_after.over(resource, Reached::OneSubresource(subresource)))
            })
            .max()
            .unwrap_or(ReadAfter::ByNothing)
    }

'''+s[j:]
i=s.index('        for ((resource, layer, level), scope) in needs {'); s=s[:i]+'''        for (resource, reached, scope) in needs.each() {
            let read_after = if !scope.reads.is_nothing() {
                ReadAfter::ByAKnownReader
            } else if scope.discards {
                ReadAfter::ByNothing
            } else {
                continue;
            };
            self.of_each_resource[resource].change_over(
                &self.graph.resources[resource],
                reached,
                |_, kept| *kept = read_after,
            );
        }
    }
}

fn most_of(read_after: &[ReadAfter]) -> ReadAfter {
    read_after
        .iter()
        .copied()
        .max()
        .unwrap_or(ReadAfter::ByNothing)
}
'''
open(p,'w').write(s)
p=C+'mod.rs'
def pick(n,a,b):
    if n==0: return a+b
    if n==1: return b
    if n==2: return '}\n\n'
    if n==3: return b.replace('`written`','`states`')
    if n==4: return b.replace('''                let index = graph.resources[access.resource]
                    .subresource_index(access.levels.start, access.layers.start);
                if written[access.resource][index] {''','''                let resource = &graph.resources[access.resource];
                let drawn = (access.layers.start, access.levels.start);
                if states[access.resource].was_written_at(resource, drawn) {''')
    return '''            (AfterTheGraph::KeptAsLeft | AfterTheGraph::HeldForThePassesAlone, true)
                if state.is_in_more_than_one_layout() =>
            {
'''
s=hunks(p,pick)
s=R(s,('mod kind_of_a_declared_access;','mod kept_for_each_subresource;\nmod kind_of_a_declared_access;'),
('use rendering_scopes::{\n    draws_over_what_the_other_drew, run_in_either_order, store_what_is_read_after, targets_of,\n};','use rendering_scopes::{draws_over_what_the_other_drew, store_what_is_read_after, targets_of};'),
('use what_a_pass_needs::{NeedsOfOneResource, what_each_resource_needs};','use what_a_pass_needs::{NeedsOfAPass, what_the_pass_needs};'),
('/// What a pass needs of each subresource it names, by resource, layer and\n/// level.\ntype NeedsOfAPass = BTreeMap<(usize, u32, u32), AccessScope>;\n\n',''),
('    let needs_of_each_pass = graph','    let mut place_among_the_needs = vec![None; graph.resources.len()];\n    let needs_of_each_pass = graph'),
('what_each_subresource_needs(graph, named)','what_the_pass_needs(graph, named, &mut place_among_the_needs)'),
('    states: Vec<Vec<SubresourceState>>,\n    /// Kept beside the states: a read moves a layout and writes nothing.\n    written: Vec<Vec<bool>>,\n','    /// By the resource\'s place among the graph\'s.\n    states: Vec<StateOfOneResource>,\n'),
('''                .map(|resource| vec![resource.entry; resource.subresource_count()])
                .collect(),
            written: graph
                .resources
                .iter()
                .map(|resource| {
                    vec![resource.holds_something_as_it_enters(); resource.subresource_count()]
                })
''','''                .map(StateOfOneResource::as_it_enters)
'''),
('''                    run_in_either_order(
                        &self.needs_of_each_pass[passed],
                        &self.needs_of_each_pass[pass],
                    )
''','''                    self.needs_of_each_pass[passed]
                        .may_run_in_either_order_with(&self.needs_of_each_pass[pass])
'''),
('''            .iter()
            .all(|((resource, layer, level), scope)| {
                let index = self.graph.resources[*resource].subresource_index(*level, *layer);
                scope.is_a_target()
                    || self.states[*resource][index]
                        .barrier_before(scope)
                        .is_none()
            })
''','''            .each()
            .all(|(resource, reached, scope)| {
                scope.is_a_target()
                    || !self.states[resource].needs_a_barrier_before(
                        &self.graph.resources[resource],
                        reached,
                        scope,
                    )
            })
'''),
('&self.graph.passes[pass], &self.written);','&self.graph.passes[pass], &self.states);'),
('''        for ((resource, layer, level), scope) in &self.needs_of_each_pass[pass] {
            let index = self.graph.resources[*resource].subresource_index(*level, *layer);
            self.touched[*resource] = true;
            self.written[*resource][index] |= scope.writes_anything();
            self.states[*resource][index].after(scope, None);
        }
''','''        for (resource, reached, scope) in self.needs_of_each_pass[pass].each() {
            self.touched[resource] = true;
            self.states[resource].access_behind_no_barrier(
                &self.graph.resources[resource],
                reached,
                scope,
            );
        }
'''),
('refuse_what_nothing_wrote(graph, pass, &self.written)','refuse_what_nothing_wrote(graph, pass, &self.states)'),
('.push(how_each_target_starts(graph, pass, &self.written));','.push(how_each_target_starts(graph, pass, &self.states));'),
('''        for ((resource_index, layer, level), scope) in &self.needs_of_each_pass[pass_index] {
            let resource = &graph.resources[*resource_index];
            self.touched[*resource_index] = true;
            let subresource_index = resource.subresource_index(*level, *layer);
            self.written[*resource_index][subresource_index] |= scope.writes_anything();
            let state = &mut self.states[*resource_index][subresource_index];
            let barrier = state.barrier_before(scope);
            if let Some(barrier) = &barrier {
                add_to_the_batch(&mut batch, resource, *layer, *level, barrier);
            }
            state.after(scope, barrier.as_ref());
        }
''','''        for (resource, reached, scope) in self.needs_of_each_pass[pass_index].each() {
            self.touched[resource] = true;
            self.states[resource].access(&graph.resources[resource], reached, scope, &mut batch);
        }
'''),
('''                .map(|subresource_states| {
                    SubresourceState::standing_for_every_one_of(subresource_states)
                })
''','''                .map(StateOfOneResource::standing_for_every_subresource)
'''),
('state.access_the_whole(resource, &closing_access, &mut batch);','state.access(resource, Reached::TheWhole, &closing_access, &mut batch);'),
('use what_a_pass_needs::','use kept_for_each_subresource::Reached;\nuse what_a_pass_needs::'))
s=re.sub(r'use std::collections::\{BTreeMap[^\n]*\n','',s)
open(p,'w').write(s)
p=C+'tests/every_topological_order_tests.rs'
s=hunks(p,lambda n,a,b:a+'    );\n}\n\n'+b)
s=R(s,('''        let passes = (0..2 + random.below(6) as usize)
            .map(|number| {
                let pass = random_pass(&mut random, &resources, number);
                with_samples_repeated(&mut random, &resources, pass)
            })
            .collect();
''','''        let pass_count = 2 + random.below(6) as usize;
        let passes = random_passes(&mut random, &resources, pass_count)
            .into_iter()
            .map(|pass| with_samples_repeated(&mut random, &resources, pass))
            .collect();
'''))
open(p,'w').write(s)
