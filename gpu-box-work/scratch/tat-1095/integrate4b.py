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
