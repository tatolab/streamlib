import re
def E(p,*prs):
    s=open(p).read()
    for a,b in prs:
        assert s.count(a)==1,(p,s.count(a),a); s=s.replace(a,b)
    open(p,'w').write(s)
M='pass_lowering/mod.rs'; T='ResourceBoundUnderItsSurfaceId'; D='let ResourceBoundUnderItsSurfaceId { surface_id, resource } = '
E(M,
('type ResourceBoundUnderItsSurfaceId = (String, BoundResource);','pub(crate) struct ResourceBoundUnderItsSurfaceId {\n    surface_id: String,\n    resource: BoundResource,\n}'),
('        self.bound.push(Arc::new((surface_id.to_owned(), resource)));\n        index.into()','        self.bound.push(Arc::new(ResourceBoundUnderItsSurfaceId {\n            surface_id: surface_id.to_owned(),\n            resource,\n        }));\n        index.into()'),
('    ) -> NamedResource {\n        let index = match self.index_of_each_history.get(&name) {','    ) -> NamedResource {\n        let bound = Arc::new(ResourceBoundUnderItsSurfaceId {\n            surface_id: surface_id.to_owned(),\n            resource,\n        });\n        let index = match self.index_of_each_history.get(&name) {'),
('                self.bound\n                    .push(Arc::new((surface_id.to_owned(), resource.clone())));\n','                self.bound.push(Arc::clone(&bound));\n'),
('        self.each_history_view\n            .insert((index, view), Arc::new((surface_id.to_owned(), resource)));\n','        self.each_history_view.insert((index, view), bound);\n'),
('''        access: &ResourceAccess,
    ) -> Result<&ResourceBoundUnderItsSurfaceId> {
        self.shared_bound_of_the_access(access).map(Arc::as_ref)
    }

    /// [`Self::bound_of_the_access`], shared with the table to outlive it.
    fn shared_bound_of_the_access(
        &self,
''',''),
('None => self.shared_bound(access.resource),','None => self.bound(access.resource),'),
('''Result<&ResourceBoundUnderItsSurfaceId> {
        self.shared_bound(index).map(Arc::as_ref)
    }

    fn shared_bound(&self, index: ResourceIndex) -> ''',''),
('''        self.bound.iter().filter_map(|bound| match bound.as_ref() {
            (surface_id, BoundResource::StorageBuffer(buffer)) => {
                Some((surface_id.as_str(), buffer))
            }
            _ => None,
        })''','''        self.bound.iter().filter_map(|bound| match &bound.resource {
            BoundResource::StorageBuffer(buffer) => Some((bound.surface_id.as_str(), buffer)),
            _ => None,
        })'''))
s=open(M).read()
s=s.replace('let (surface_id, resource) = bound.bound_of_the_access(access)?;',D+'bound.bound_of_the_access(access)?.as_ref();')
s=s.replace('let (_, BoundResource::Texture(registration)) = bound.bound_of_the_access(access)? else {','let BoundResource::Texture(registration) = &bound.bound_of_the_access(access)?.resource else {')
open(M,'w').write(s)
for p,x in(('pass_lowering/mip_chain_fill.rs','source'),('pass_lowering/whole_texture_clear.rs','destination')):
    E(p,('let (surface_id, resource) = bound.bound_of_the_access(%s)?;'%x,'let bound_to = bound.bound_of_the_access(%s)?;\n    let (surface_id, resource) = (&bound_to.surface_id, &bound_to.resource);'%x))
A='pass_lowering/accesses_of_a_lowered_pass.rs'
s=open(A).read(); i=s.index('    for access in declared {'); j=s.index('        refuse_subresources_the_bound',i)
s=s[:i]+'''    for access in declared {
        let is_sampled = matches!(access.usage, AccessUsage::SampledRead { .. });
        let resource_index = access.resource.value() as usize;
        if is_sampled
            && let Some(Some((first, place))) = first_sampled_read_of.get(resource_index)
            && first.history == access.history
            && first.subresources == access.subresources
        {
            lowered[*place].shader_stages |= shader_stages_of(access.stages);
            continue;
        }
        if is_sampled && let Some(first) = first_sampled_read_of.get_mut(resource_index) {
            first.get_or_insert((access, lowered.len()));
        }
        let bound_to = bound.bound_of_the_access(access)?;
        let (surface_id, resource) = (&bound_to.surface_id, &bound_to.resource);
'''+s[j:]
s=s.replace('&self.bound.0','&self.bound.surface_id').replace('&self.bound.1','&self.bound.resource')
open(A,'w').write(s)
C='render_graph_compile/'
p=C+'state_of_each_resource.rs'; s=open(p).read().replace('StateOfOneSubresource','SubresourceStateAndWhetherWritten')
i=s.index('fn add_for_the_whole('); s=s[:i]+'''/// Add `barrier`, over what `reached` says of `resource`, to `batch`.
fn add_to_the_batch(
    batch: &mut BarrierBatchBeingPlanned,
    resource: &GraphResource,
    reached: Reached,
    barrier: &BarrierNeeded,
) {
    match (resource.key, barrier.layouts) {
        (GraphResourceKey::Image(image), Some(layouts)) => {
            let transition = OneTransition {
                image,
                aspect: resource.aspect,
                src: barrier.src,
                dst: barrier.dst,
                layouts,
            };
            match reached {
                Reached::TheWhole => batch.add_whole_image(
                    transition,
                    0..resource.mip_levels,
                    0..resource.array_layers,
                ),
                Reached::OneSubresource(subresource) => {
                    batch.add_image_subresource(transition, subresource);
                }
            }
        }
        (GraphResourceKey::Image(image), None) => debug_assert!(
            false,
            "a barrier over image {image} with no layout, refused before any is planned"
        ),
        (GraphResourceKey::Buffer(buffer), _) => batch.add_buffer(buffer, barrier),
    }
}
'''
for a,b in (('add_for_the_whole(batch, resource, &barrier);','add_to_the_batch(batch, resource, Reached::TheWhole, &barrier);'),
 ('add_for_one_subresource(batch, resource, (layer, level), &barrier);','add_to_the_batch(batch, resource, Reached::OneSubresource((layer, level)), &barrier);'),
 ('add_for_one_subresource(batch, resource, subresource, &barrier);','add_to_the_batch(batch, resource, Reached::OneSubresource(subresource), &barrier);'),
 ('/// What the passes so far left one resource in.\npub(super) enum','''/// What of its resource one barrier covers.
#[derive(Clone, Copy)]
enum Reached {
    TheWhole,
    /// By its layer and level.
    OneSubresource((u32, u32)),
}

/// What the passes so far left one resource in.
pub(super) enum'''),
 ('''    /// Whether anything wrote the subresource at `index`, by
    /// [`GraphResource::subresource_index`].
    pub(super) fn was_written_at(&self, index: usize) -> bool {''','''    /// Whether anything wrote the `(layer, level)` subresource of `resource`.
    pub(super) fn was_written_at(
        &self,
        resource: &GraphResource,
        (layer, level): (u32, u32),
    ) -> bool {'''),
 ('=> each[index].written','=> {\n                each[resource.subresource_index(level, layer)].written\n            }')):
    assert s.count(a)==1,(s.count(a),a); s=s.replace(a,b)
open(p,'w').write(s)
s=open(C+'mod.rs').read()
s=re.sub(r'let index =\s*resource\.subresource_index\(access\.levels\.start, access\.layers\.start\);\s*if !states\[access\.resource\]\.was_written_at\(index\) \{','let drawn = (access.layers.start, access.levels.start);\n                    if !states[access.resource].was_written_at(resource, drawn) {',s)
assert 'was_written_at(resource, drawn)' in s
open(C+'mod.rs','w').write(s)
E(C+'mod.rs',
('''        let mip_levels = self.mip_levels;
        (0..self.array_layers)
            .flat_map(move |layer| (0..mip_levels).map(move |level| (layer, level)))
    }
}
''','''        each_layer_and_level(0..self.mip_levels, 0..self.array_layers)
    }
}

/// Each of `levels` of each of `layers`, as `(layer, level)`, layer by layer.
fn each_layer_and_level(
    levels: Range<u32>,
    layers: Range<u32>,
) -> impl Iterator<Item = (u32, u32)> {
    layers.flat_map(move |layer| levels.clone().map(move |level| (layer, level)))
}
'''),
('''        let (levels, layers) = if resource.is_an_image() {
            (self.levels.clone(), self.layers.clone())
        } else {
            (0..1, 0..1)
        };
        layers.flat_map(move |layer| levels.clone().map(move |level| (layer, level)))
''','''        if resource.is_an_image() {
            each_layer_and_level(self.levels.clone(), self.layers.clone())
        } else {
            each_layer_and_level(0..1, 0..1)
        }
'''),
('''    let mut touched = vec![false; graph.resources.len()];
''','''    let mut touched = vec![false; graph.resources.len()];
    let mut place_among_the_needs = vec![None; graph.resources.len()];
'''),
('in what_each_resource_needs(graph, pass).map_err(refused)? {','in\n            what_each_resource_needs(graph, pass, &mut place_among_the_needs).map_err(refused)?\n        {'))
E(C+'what_a_pass_needs.rs',
('''/// image as a buffer or a buffer as an image.
pub(super)''','''/// image as a buffer or a buffer as an image. `place_among_the_needs` holds
/// `None` for each of the graph's resources, and does again on success: one
/// buffer serves every pass.
pub(super)'''),
('    pass: &PassOfTheGraph,\n) -> Result<Vec','    pass: &PassOfTheGraph,\n    place_among_the_needs: &mut [Option<usize>],\n) -> Result<Vec'),
('''        match needs
            .iter_mut()
            .find(|(named, _)| *named == access.resource)
        {
            None => needs.push((
                access.resource,
                needs_of_one_access(access, resource, scope),
            )),
            Some((_, NeedsOfOneResource::OfTheWhole(earlier)))
''','''        let Some(place) = place_among_the_needs[access.resource] else {
            place_among_the_needs[access.resource] = Some(needs.len());
            needs.push((
                access.resource,
                needs_of_one_access(access, resource, scope),
            ));
            continue;
        };
        match &mut needs[place].1 {
            NeedsOfOneResource::OfTheWhole(earlier)
'''),
('            Some((_, earlier)) => add_to','            earlier => add_to'),
('    needs.sort_unstable_by_key','    for (resource, _) in &needs {\n        place_among_the_needs[*resource] = None;\n    }\n    needs.sort_unstable_by_key'))
s=open(C+'barrier_planning.rs').read(); i=s.index('        let mut images = Vec::new();\n        for (transition, covered)'); j=s.index('    }\n}\n',s.index('ranges {',i)); print(s[i:j+200])
