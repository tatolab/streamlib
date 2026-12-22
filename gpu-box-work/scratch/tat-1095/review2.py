import os
def E(p,*prs):
    s=open(p).read()
    for a,b in prs:
        assert s.count(a)==1,(p,s.count(a),a); s=s.replace(a,b)
    open(p,'w').write(s)
C='render_graph_compile/'
E(C+'barrier_planning.rs',
('''            let ranges = match covered {
                SubresourcesCovered::Whole { levels, layers } => vec![(levels, layers)],
                SubresourcesCovered::Each(subresources) => ranges_covering(&subresources),
            };
            for (levels, layers) in ranges {
                images.push(ImageBarrierOfABatch {
                    image: transition.image,
                    aspect: transition.aspect,
                    levels,
                    layers,
                    src: transition.src,
                    dst: transition.dst,
                    old_layout: transition.layouts.0,
                    new_layout: transition.layouts.1,
                });
            }
''','''            match covered {
                SubresourcesCovered::Whole { levels, layers } => {
                    images.push(transition.over(levels, layers));
                }
                SubresourcesCovered::Each(subresources) => images.extend(
                    ranges_covering(&subresources)
                        .into_iter()
                        .map(|(levels, layers)| transition.over(levels, layers)),
                ),
            }
'''),
('/// The subresources of its image one transition covers.\n','''impl OneTransition {
    fn over(&self, levels: Range<u32>, layers: Range<u32>) -> ImageBarrierOfABatch {
        ImageBarrierOfABatch {
            image: self.image,
            aspect: self.aspect,
            levels,
            layers,
            src: self.src,
            dst: self.dst,
            old_layout: self.layouts.0,
            new_layout: self.layouts.1,
        }
    }
}

/// The subresources of its image one transition covers.
'''))
p=C+'tests/golden_barrier_list_tests.rs'; s=open(p).read()
i=s.index('            "\\"values\\" is a buffer, and the pass names it as an image"'); j=s.index('\n}\n',i)+3
s=s[:j]+'''
/// A pass cannot hold one level in two layouts, whether its accesses name the
/// whole image or part of it; the first level they disagree on is named.
///
/// Fail-without-fix: join what two accesses need without comparing their
/// layouts, and the pass compiles with one of them in the other's layout.
#[test]
fn an_image_a_pass_names_in_two_layouts_is_refused_naming_the_level() {
    let sampled = GraphAccessKind::SampledRead;
    let stored = GraphAccessKind::StorageImage {
        reads: true,
        writes: false,
    };
    let whole = (0..2, 0..2);
    let last_level_of_the_last_layer = (1..2, 1..2);
    for (first, second, level, layer) in [
        (whole.clone(), whole.clone(), 0, 0),
        (whole.clone(), last_level_of_the_last_layer.clone(), 1, 1),
        (last_level_of_the_last_layer.clone(), whole, 1, 1),
        (
            last_level_of_the_last_layer.clone(),
            last_level_of_the_last_layer,
            1,
            1,
        ),
    ] {
        let over = |kind, (levels, layers)| GraphAccess {
            levels,
            layers,
            ..access(0, kind, VulkanStage::COMPUTE_SHADER)
        };
        let graph = RenderGraphOfOneCompile {
            resources: vec![GraphResource {
                mip_levels: 2,
                array_layers: 2,
                ..color_image(
                    1,
                    "picture",
                    SubresourceState::never_written(),
                    AfterTheGraph::KeptAsLeft,
                )
            }],
            passes: vec![
                pass("empty", GraphPassKind::Compute, Vec::new()),
                pass(
                    "dispatch",
                    GraphPassKind::Compute,
                    vec![over(sampled, first), over(stored, second)],
                ),
            ],
        };
        assert_eq!(
            compile_the_render_graph(&graph),
            Err(RenderGraphRefused {
                pass: 1,
                why: format!(
                    "level {level} of layer {layer} of \\"picture\\" is named in two layouts"
                ),
            })
        );
    }
}
'''+s[j:]
open(p,'w').write(s)
R=os.path.expanduser('~/worktrees/scratch/tat-1095/revertsa.py')
E(R,("'entrycheck':('pass_recording.rs'","'layoutconflict':(C+'what_a_pass_needs.rs','if earlier.layout != scope.layout {','if earlier.layout != scope.layout && resource.name.is_empty() {'),\n'entrycheck':('pass_recording/mod.rs'"),
("            AccessUsage::SampledRead { .. } => {\\n'","matches!(access.usage, AccessUsage::SampledRead { .. })'"),
("            AccessUsage::SampledRead { .. } | AccessUsage::StorageImage { .. } => {\\n'","matches!(access.usage, AccessUsage::SampledRead { .. } | AccessUsage::StorageImage { .. })'"),
("(L,'            first.shader_stages |= shader_stages_of(access.stages);\\n','            let _ = first;\\n')","(L,'lowered[*place].shader_stages |= shader_stages_of(access.stages);','let _ = place;')"))
