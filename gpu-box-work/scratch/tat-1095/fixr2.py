import os,subprocess
exec(open(os.path.expanduser('~/worktrees/scratch/tat-1095/fixr1.py')).read().split('# --- compiles_as')[0])
K='vulkan/rhi/kernels/vulkan_graphics_kernel/'; T='core/compiler/compiler_ops/subprocess_escalate/graphics/tests/'
s=open(R+K+'offscreen_drawing.rs').read()
i=s.index('        let store_op_of ='); j=s.index(';\n',i)+2
s=s[:i]+"""        let store_op_at =
            |attachment: usize| store_op_of(stores.get(attachment).copied().unwrap_or_default());
"""+s[j:]
for a in ('store_op_of(index)','store_op_of(pass.color_attachments.len())'):
    assert s.count(a)==1; s=s.replace(a,a.replace('_of(','_at(',1))
s=s.replace("""    layout_the_attachment_enters_from,
};""","""    layout_the_attachment_enters_from, load_op_and_clear_value_of, store_op_of,
};""",1)
open(R+K+'offscreen_drawing.rs','w').write(s)
sub(RG+'tests/reference_checker.rs',
("""        if !left_for_later_readers(resource) || !touched_by_a_pass(earlier_graph, *index) {
""","""        if !left_for_later_readers(resource)
            || !holds_or_was_touched_by(earlier_graph, earlier, *index)
        {
"""),
("""/// Whether a pass of `graph` names the resource at `index`.
fn touched_by_a_pass(graph: &RenderGraphOfOneCompile, index: usize) -> bool {
    graph
        .passes
        .iter()
        .any(|pass| pass.accesses.iter().any(|access| access.resource == index))
}
""","""/// Whether a pass `compiled` runs names the resource at `index` of `graph`, or
/// one it leaves out does and the resource entered holding something: there is
/// nothing to leave for a reader in one nothing has written.
fn holds_or_was_touched_by(
    graph: &RenderGraphOfOneCompile,
    compiled: &CompiledRenderGraph,
    index: usize,
) -> bool {
    let names_it = |pass: &PassOfTheGraph| {
        pass.accesses.iter().any(|access| access.resource == index)
    };
    compiled
        .order
        .iter()
        .any(|&pass| names_it(&graph.passes[pass]))
        || (!graph.resources[index].entry.was_never_written() && graph.passes.iter().any(names_it))
}
"""),
("    check_the_graph_closed(graph, subresources)\n","    check_the_graph_closed(graph, compiled, subresources)\n"),
("""fn check_the_graph_closed(
    graph: &RenderGraphOfOneCompile,
""","""fn check_the_graph_closed(
    graph: &RenderGraphOfOneCompile,
    compiled: &CompiledRenderGraph,
"""),
("""        if !touched_by_a_pass(graph, index) {
            continue;
        }
""","""        if !holds_or_was_touched_by(graph, compiled, index) {
            let said_written = !compiled.states_left[index].was_never_written();
            if resource.entry.was_never_written() && said_written {
                return Err(format!(
                    "{} is left as though written, and no pass touched it",
                    resource.name
                ));
            }
            continue;
        }
"""))
sub(RG+'tests/culled_pass_tests.rs',
("""/// Fail-without-fix: count every later read as one of this write""","""/// A source nothing has written is still that once the copy out of it is left
/// out, whatever later work finds it: taken for written, a later copy of it
/// would run.
///
/// Fail-without-fix: close the graph over every resource a pass names, and the
/// source is moved to `GENERAL` and left there as though written.
#[test]
fn a_never_written_source_of_a_culled_copy_is_left_never_written() {
    let never = SubresourceState::never_written();
    for after_the_graph in [
        AfterTheGraph::KeptAsLeft,
        AfterTheGraph::LeftForLaterReaders,
        AfterTheGraph::LeftInTheLayoutItEnteredIn,
    ] {
        let graph = RenderGraphOfOneCompile {
            resources: vec![
                color_image(1, "source", never, after_the_graph),
                color_image(2, "transient", never, AfterTheGraph::HeldForThePassesAlone),
            ],
            passes: vec![pass(
                "copy it",
                GraphPassKind::Copy,
                vec![
                    access(0, GraphAccessKind::TransferSource, VulkanStage::NONE),
                    access(
                        1,
                        GraphAccessKind::TransferDestination { discards: false },
                        VulkanStage::NONE,
                    ),
                ],
            )],
        };
        let compiled = compile_the_render_graph(&graph).expect("the graph compiles");
        check_against_the_reference(&graph, &compiled).expect("the reference finds it sound");
        assert!(compiled.order.is_empty());
        assert_eq!(compiled.states_left[0], never, "{after_the_graph:?}");
        assert!(compiled.closing_barriers.images.is_empty());
    }
}

/// Fail-without-fix: count every later read as one of this write"""))
sub(RG+'tests/compiles_kept_tests.rs',
("""/// Fail-without-fix: compare the handles too, and a pool's next frame
/// compiles again.""","""/// Fail-without-fix: compare the handles too, or what the tests call each
/// pass, and a pool's next frame compiles again."""),
("""    next.resources[1].key = GraphResourceKey::Image(12);
""","""    next.resources[1].key = GraphResourceKey::Image(12);
    next.passes[0].name = "sample the next frame".to_owned();
"""))
sub(T+'draws_sharing_a_rendering_scope_tests.rs',
("""/// draw it draws over, still draws last over it.
///
/// Fail-without-fix: start the scope's target again at the later draw, and the
/// first draw's half is lost.
""","""/// draw it draws over, still draws last over it.
///
/// Fail-without-fix: start the scope's target again at the later draw, and the
/// first draw's half is lost; record each draw in a scope of its own, and three
/// are begun.
"""),
("""    let response = answered(
""","""    let scopes_begun = || -> u64 {
        [&below, &elsewhere, &above]
            .map(|kernel_id| {
                registry
                    .graphics_kernel_the_helper_draws(sandbox.host_inner(), kernel_id)
                    .expect("a registered kernel")
                    .host_inner()
                    .rendering_scopes_begun
                    .load(Ordering::Relaxed)
            })
            .iter()
            .sum()
    };
    let begun_before = scopes_begun();
    let response = answered(
"""),
("""        panic!("the batch was refused: {response:?}");
    };
""","""        panic!("the batch was refused: {response:?}");
    };
    assert_eq!(
        scopes_begun() - begun_before,
        2,
        "one scope for the two draws into the shared target, one for the other"
    );
"""),
("""use super::*;
""","""use std::sync::atomic::Ordering;

use super::*;
"""))
sub(T+'a_retained_program_s_render_graph_tests.rs',
("""/// A program inverting the registered texture""","""/// A copy out of a surface nothing has written is refused by the first tick
/// that runs it, though a tick before left it out.
///
/// Fail-without-fix: leave the surface the culled copy names in a layout for
/// its readers, and the next tick takes it for written and copies it.
#[test]
fn a_never_written_source_a_tick_left_uncopied_is_refused_by_the_next_that_copies_it() {
    const SHOW_THE_COPY: u32 = 0;
    let helper = HelperDeclaringPrograms::of_the_node("uncopied_source_node");
    let [_source, _seen] =
        ["uncopied-source", "uncopied-seen"].map(|id| a_registered_texture(&helper.sandbox, id, SIDE));
    let show_the_copy = a_draw(&helper.invert, 2, Some(1), None, a_fixed_square(SIDE));
    let kept = helper.declare_ok(a_program(
        "uncopied source",
        vec![
            a_surface("uncopied-source"),
            EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
                name: "uncopied-scratch".to_string(),
                shape: a_drawn_sampled_and_copied_shape(a_fixed_square(SIDE)),
            }),
            a_surface("uncopied-seen"),
        ],
        vec![
            a_copy(0, 1, None),
            a_draw_pass(enabled_by(show_the_copy, SHOW_THE_COPY)),
        ],
        Vec::new(),
    ));

    let mut not_shown = a_delta_of(&kept, 1);
    not_shown.pass_enabled.set(SHOW_THE_COPY, false);
    helper.tick_ran(&not_shown);
    let shown = helper.tick(&a_delta_of(&kept, 2));

    assert_eq!(shown.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(refusal_of(&shown), Some(FrameProgramTickRefusal::RunRefused));
}

/// A program inverting the registered texture"""),
("a_registered_texture, a_registered_texture_of_levels, a_surface, paint_once, refusal_of,","a_registered_texture, a_registered_texture_of_levels, a_surface, enabled_by, paint_once, refusal_of,"))
# the clear
D=G+'pass_lowering/tests/'
subprocess.run(['git','-C',R,'mv',D+'buffer_copy_subresource_tests.rs',D+'what_a_copy_or_a_clear_reaches_tests.rs'],check=True)
sub(D+'mod.rs',('mod buffer_copy_subresource_tests;\n',''))
s=open(R+D+'mod.rs').read(); k=s.rindex('_tests;\n')+8; s=s[:k]+'mod what_a_copy_or_a_clear_reaches_tests;\n'+s[k:]; open(R+D+'mod.rs','w').write(s)
sub(D+'what_a_copy_or_a_clear_reaches_tests.rs',
("""//! What a copy between a buffer and a cube with a mip chain counts as
//! touching: the one level of the one face its pixels are, and no other.
""","""//! What a copy and a clear of a cube with a mip chain count as touching: one
//! with a buffer the one level of the one face its pixels are and no other, one
//! between textures and a clear every level of every face.
"""),
("""    /// Draw over the second level of the cube's third face, `load`ing it.
""","""    /// Clear the cube, naming the first level of its first face alone.
    fn clear_naming_one_level(&mut self) {
        let cleared = ResourceAccess::of(
            self.cube,
            AccessUsage::TransferDestination,
            PassStages::TRANSFER,
        )
        .of_subresources(SubresourceRange::level_of_layer(0, 0));
        self.bound
            .push(pass_of(
                "clear",
                PassKind::Clear(ClearValue::Color([0.0; 4])),
                vec![cleared],
            ))
            .expect("the clear declares");
    }

    /// Draw over the second level of the cube's third face, `load`ing it.
"""))
s=open(R+D+'what_a_copy_or_a_clear_reaches_tests.rs').read()
s+="""
/// Fail-without-fix: have a clear reach the level it names alone, and the draw
/// keeping another waits for nothing and starts as over one nothing wrote.
#[test]
fn a_clear_naming_one_level_writes_every_level_of_every_face() {
    let Some(mut list) = ListOverACubeAndABuffer::new(false) else {
        println!("a_clear_naming_one_level_writes_every_level: no GPU, skipping");
        return;
    };
    list.clear_naming_one_level();
    list.draw_into_a_level_no_buffer_copy_reaches(LoadOp::Load);

    assert_eq!(
        reached_by_the_textures_of(&list.lowered()),
        [(0..LEVELS, 0..6)]
    );
    let compiled = list.compiled().expect("the graph compiles");
    assert_eq!(compiled.attachment_starts[1], [AttachmentStart::Loaded]);
    let [barrier] = &compiled.barriers_before[1].images[..] else {
        panic!("the draw is behind other than one barrier");
    };
    assert_eq!((barrier.levels.clone(), barrier.layers.clone()), (1..2, 2..3));
    assert_eq!(barrier.old_layout, VulkanLayout::TRANSFER_DST_OPTIMAL);
    assert!(barrier.src.covers(StagesAndAccesses::of(
        VulkanStage::ALL_TRANSFER,
        VulkanAccess::TRANSFER_WRITE
    )));
}

/// Fail-without-fix: have a clear reach the level it names alone, and the draw
/// runs for the copy that reads its level after the clear overwrote it.
#[test]
fn a_draw_into_a_level_a_clear_does_not_name_is_culled_where_the_clear_overwrites_it() {
    let Some(mut list) = ListOverACubeAndABuffer::new(true) else {
        println!("a_draw_into_a_level_a_clear_does_not_name: no GPU, skipping");
        return;
    };
    list.draw_into_a_level_no_buffer_copy_reaches(LoadOp::Clear(ClearValue::Color([0.0; 4])));
    list.clear_naming_one_level();
    let twin = a_cube(&list.gpu);
    let twin = bound_texture(&mut list.bound, "twin", &twin);
    list.copy("duplicate", list.cube, twin);

    assert_eq!(list.compiled().expect("the graph compiles").order, [1, 2]);
}
"""
s=s.replace("""use crate::core::rhi::{PixelFormat, TextureDescriptor};
""","""use crate::core::rhi::{PixelFormat, TextureDescriptor};
use crate::vulkan::rhi::{StagesAndAccesses, VulkanAccess, VulkanStage};
""",1)
open(R+D+'what_a_copy_or_a_clear_reaches_tests.rs','w').write(s)
