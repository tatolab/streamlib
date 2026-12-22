import os,re
S=os.path.expanduser('~/worktrees/scratch/tat-1095/')
s=open(S+'integrate4.py').read(); exec(s[:s.index("p='pass_lowering/accesses_of_a_lowered_pass.rs'")])
p='render_graph_of_the_lowered_passes.rs'
s=hunks(p,lambda n,a,b:'        #[cfg(test)]\n'+a); open(p,'w').write(s)
p=C+'barrier_planning.rs'
s=hunks(p,lambda n,a,b:a.replace('BufferBarrierOfABatch>','BufferBarrierOfABatch<usize>'))
s=R(s,('layers: Range<u32>) -> ImageBarrierOfABatch {','layers: Range<u32>) -> ImageBarrierOfABatch<usize> {')); open(p,'w').write(s)
p=C+'what_is_read_after.rs'
s=hunks(p,lambda n,a,b:'''                        AfterTheGraph::LeftForLaterReaders
                        | AfterTheGraph::LeftInTheLayoutItEnteredIn => ReadAfter::ByAKnownReader,
                    })
'''); open(p,'w').write(s)
p=C+'mod.rs'
def pick(n,a,b):
    if n==0: return b+a
    if n==1: return a+'pub(crate) use compiles_kept::{CompileFound, RenderGraphCompilesKept};\n'
    a=a.replace('access(&graph.resources[resource], reached,','access(graph, resource, reached,').replace('-> BarrierBatch','-> GraphBarrierBatch').replace('Result<(), String>','Result<(), WhyAPassIsRefused>').replace('state.access(resource, Reached','state.access(graph, index, Reached')
    return a
s=hunks(p,pick)
s=R(s,('''use compiles_kept::{CompileFound, RenderGraphCompilesKept};
''','''use compiles_kept::{CompileFound, RenderGraphCompilesKept};
'''))
open(p,'w').write(s)
p=C+'state_of_each_resource.rs'; s=open(p).read()
s=R(s,('''    /// Add to `batch` the barriers `scope`, an access of what is `reached` of
    /// `resource`, needs, and leave it as the access does.
    pub(super) fn access(
        &mut self,
        resource: &GraphResource,
''','''    /// Add to `batch` the barriers `scope`, an access of what is `reached` of
    /// the resource at `place` among `graph`'s, needs, and leave it as the
    /// access does.
    pub(super) fn access(
        &mut self,
        graph: &RenderGraphOfOneCompile,
        place: usize,
'''),('''        self.0.change_over(resource, reached, |reached, kept| {
            if let Some(barrier) = kept.accessed_by(scope) {
                add_to_the_batch(batch, resource, reached, &barrier);''','''        let resource = &graph.resources[place];
        self.0.change_over(resource, reached, |reached, kept| {
            if let Some(barrier) = kept.accessed_by(scope) {
                add_to_the_batch(batch, (place, resource), reached, &barrier);'''),
('/// Add `barrier`, over what `reached` says of `resource`, to `batch`.','/// Add `barrier`, over what `reached` says of `resource`, which is at `place`\n/// among the graph\'s, to `batch`.'),
('''    batch: &mut BarrierBatchBeingPlanned,
    resource: &GraphResource,
    reached: Reached,
    barrier''','''    batch: &mut BarrierBatchBeingPlanned,
    (place, resource): (usize, &GraphResource),
    reached: Reached,
    barrier'''),
('match (resource.key, barrier.layouts)','match (resource.is_an_image(), barrier.layouts)'),
('(GraphResourceKey::Image(image), Some(layouts))','(true, Some(layouts))'),
('                image,\n','                image: place,\n'),
('(GraphResourceKey::Image(image), None)','(true, None)'),
('a barrier over image {image} with no layout','a barrier over the image at {place} with no layout'),
('(GraphResourceKey::Buffer(buffer), _) => batch.add_buffer(buffer, barrier)','(false, _) => batch.add_buffer(place, barrier)'),
('GraphResource, GraphResourceKey, SubresourceState','GraphResource, RenderGraphOfOneCompile, SubresourceState'))
open(p,'w').write(s)
p=C+'what_a_pass_needs.rs'; s=open(p).read()
s=R(s,('-> Result<NeedsOfAPass, String>','-> Result<NeedsOfAPass, WhyAPassIsRefused>'),
('-> Result<AccessScope, String>','-> Result<AccessScope, WhyAPassIsRefused>'),
('buffer_as_an_image(resource, &scope)?;','buffer_as_an_image(graph, access.resource, &scope)?;'),
('both_in_one_layout(resource, (0, 0), earlier','both_in_one_layout(access.resource, (0, 0), earlier'),
('both_in_one_layout(resource, subresource, noted.get()','both_in_one_layout(access.resource, subresource, noted.get()'),
('`subresource` of `resource`; refused','`subresource` of the resource at `place`; refused'),
('''fn both_in_one_layout(
    resource: &GraphResource,''','''fn both_in_one_layout(
    place: usize,'''),
('''        return Err(format!(
            "level {level} of layer {layer} of {:?} is named in two layouts",
            resource.name
        ));''','''        return Err(WhyAPassIsRefused {
            resource: place,
            what: WhatIsWrongWithAnAccess::NamedInTwoLayouts { level, layer },
        });'''),
('''    resource: &GraphResource,
    scope: &AccessScope,
) -> Result<(), String> {
    if resource''','''    graph: &RenderGraphOfOneCompile,
    place: usize,
    scope: &AccessScope,
) -> Result<(), WhyAPassIsRefused> {
    let resource = &graph.resources[place];
    if resource'''),
(''') -> Result<(), String> {''',''') -> Result<(), WhyAPassIsRefused> {'''))
i=s.index('    let (is, named_as) ='); s=s[:i]+'''    Err(WhyAPassIsRefused {
        resource: place,
        what: if resource.is_an_image() {
            WhatIsWrongWithAnAccess::AnImageNamedAsABuffer
        } else {
            WhatIsWrongWithAnAccess::ABufferNamedAsAnImage
        },
    })
}
'''
m=re.search(r'use super::\{[^}]*\};',s); names=set(re.findall(r'\w+',m.group(0)[len('use super::'):]))|{'WhatIsWrongWithAnAccess','WhyAPassIsRefused'}
s=s.replace(m.group(0),'use super::{'+', '.join(sorted(names))+'};')
open(p,'w').write(s)
