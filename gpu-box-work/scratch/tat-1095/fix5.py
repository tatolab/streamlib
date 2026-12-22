import sys
R=sys.argv[1]+'/runtime/streamlib-engine/src/core/context/gpu_context/render_graph_compile/'
def E(f,*prs):
    s=open(R+f).read()
    for a,b,*n in prs:
        n=n[0] if n else 1
        assert s.count(a)==n,(f,a,s.count(a)); s=s.replace(a,b)
    open(R+f,'w').write(s)
E('mod.rs',("    touched: Vec<bool>,\n",""),("            touched: vec![false; graph.resources.len()],\n",""),
 ("            self.touched[*resource] = true;\n",""),("            self.touched[*resource_index] = true;\n",""),
 ("close_the_graph(self.graph, &self.touched, &mut self.states)","close_the_graph(self.graph, &mut self.states)"),
 ("    touched: &[bool],\n",""),
 ("    for (index, resource) in graph.resources.iter().enumerate() {\n        if !touched[index] {\n            continue;\n        }\n",
  """    // One only a culled pass names is left as its readers find it too.
    let mut named_by_a_pass = vec![false; graph.resources.len()];
    for access in graph.passes.iter().flat_map(|pass| &pass.accesses) {
        named_by_a_pass[access.resource] = true;
    }
    for (index, resource) in graph.resources.iter().enumerate() {
        if !named_by_a_pass[index] {
            continue;
        }
"""))
E('tests/rendering_scope_tests.rs',("    let it_clears = vec![first(), first()];\n","""    let mut clears_one_target = also_into(over(&[]), 1);
    clears_one_target.accesses[0].kind = color_target(TargetLoad::Clear);
    let it_clears = vec![also_into(first(), 1), clears_one_target];
"""))
E('tests/culled_pass_tests.rs',("/// Fail-without-fix: count every later read","""/// An export only a culled pass reads is left for its readers all the same.
///
/// Fail-without-fix: close only over what the passes that ran named, and the
/// export stays in the layout it was drawn in.
#[test]
fn an_export_only_a_culled_pass_reads_is_still_left_for_its_readers() {
    let drawn = SubresourceState::written_in(
        VulkanLayout::COLOR_ATTACHMENT_OPTIMAL,
        StagesAndAccesses::of(
            VulkanStage::COLOR_ATTACHMENT_OUTPUT,
            VulkanAccess::COLOR_ATTACHMENT_WRITE,
        ),
    );
    let never = SubresourceState::never_written();
    let graph = RenderGraphOfOneCompile {
        resources: vec![
            color_image(1, "export", drawn, AfterTheGraph::LeftForLaterReaders),
            color_image(2, "transient", never, AfterTheGraph::HeldForThePassesAlone),
        ],
        passes: vec![draw("sample it", &[0], 1, TargetLoad::Clear)],
    };
    let compiled = compile_the_render_graph(&graph).expect("the graph compiles");
    check_against_the_reference(&graph, &compiled).expect("the reference finds it sound");
    assert!(compiled.order.is_empty());
    assert_eq!(
        compiled.states_left[0].layout,
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL
    );
}

/// Fail-without-fix: count every later read"""),
 ("use crate::vulkan::rhi::VulkanStage;","use crate::vulkan::rhi::{StagesAndAccesses, VulkanAccess, VulkanStage};"),
 ("use super::super::{\n","use streamlib_consumer_rhi::VulkanLayout;\n\nuse super::super::{\n"))
