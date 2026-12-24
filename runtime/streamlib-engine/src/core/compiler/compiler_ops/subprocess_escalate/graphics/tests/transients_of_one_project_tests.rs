// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The textures the transients of a project's programs share: within one
//! program those no two passes need at once, and across nodes those every
//! frame draws whole first, each node drawing its own picture through them.

use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    ProjectWithNodesOnTheBeat, a_helper_and_its_worker, assert_it_ran, send_on_a_thread,
};
use super::retained_frame_program_under_test::{
    BLUE, BLUE_RGBA, GREEN, GREEN_RGBA, HelperDeclaringPrograms, RED, RED_RGBA, a_delta_of, a_draw,
    a_draw_pass, a_drawn_sampled_and_copied_shape, a_fixed_square, a_program, a_registered_texture,
    a_surface, taking_its_color_per_frame, with_the_color,
};
use super::{
    INVERT_SAMPLED_INPUT_FRAGMENT_SLANG, register_from_slang, register_graphics_kernel_or_panic,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_lifecycle::release_everything_a_torn_down_helper_held;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestFrameProgramResource,
    EscalateRequestTextureHeldByTheEngine,
};

const SIDE: u32 = 16;

/// The transients [`a_chain_into`] draws through.
const TRANSIENTS_OF_A_CHAIN: [&str; 4] = ["first", "second", "third", "fourth"];

/// A program painting the color its delta carries into one transient, then
/// inverting it through three more and into `surface_id`: the color as it
/// was painted, inverted four times.
fn a_chain_into(
    helper: &HelperDeclaringPrograms,
    surface_id: &str,
) -> EscalateRequestDeclareFrameProgram {
    let area = || a_fixed_square(SIDE);
    let resources = TRANSIENTS_OF_A_CHAIN
        .map(|name| {
            EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
                name: name.to_string(),
                shape: a_drawn_sampled_and_copied_shape(area()),
            })
        })
        .into_iter()
        .chain([a_surface(surface_id)])
        .collect();
    let paint = taking_its_color_per_frame(a_draw(&helper.paint, 0, None, Some(RED), area()));
    let inverts =
        (1..4).map(|target| a_draw(&helper.invert, target, Some(target - 1), None, area()));
    let show = a_draw(&helper.invert, 4, Some(3), None, area());
    a_program(
        "chain",
        resources,
        std::iter::once(paint)
            .chain(inverts)
            .chain([show])
            .map(a_draw_pass)
            .collect(),
        Vec::new(),
    )
}

/// `helper`, its inverting kernel holding a descriptor set for each of a
/// chain's passes in both frames in flight.
fn drawing_chains(mut helper: HelperDeclaringPrograms) -> HelperDeclaringPrograms {
    let mut registration = register_from_slang(
        "retained-invert-of-a-chain",
        INVERT_SAMPLED_INPUT_FRAGMENT_SLANG,
    );
    registration.descriptor_sets_in_flight = 2 * TRANSIENTS_OF_A_CHAIN.len() as u32;
    helper.invert =
        register_graphics_kernel_or_panic(&helper.sandbox, &helper.registry, registration)
            .handle_id;
    helper
}

/// How many textures the transients of the nodes over `helper`'s GPU hold.
fn transient_textures_held(helper: &HelperDeclaringPrograms) -> usize {
    helper
        .sandbox
        .host_inner()
        .transient_textures()
        .held_count()
}

/// Two nodes of a project, each inverting a color through four transients,
/// draw every tick's picture through two textures. One node torn down
/// leaves the other drawing through them, and the last lets both go.
///
/// Fail-without-fix: hold a texture for each transient, and they hold eight;
/// release a texture with the first node holding it, and the second node's
/// next tick is refused.
#[test]
fn two_nodes_draw_through_the_two_textures_one_needs() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[]);
    let [one, other] = ["one_chain", "other_chain"].map(|node| {
        drawing_chains(HelperDeclaringPrograms::of_the_node_over(
            node,
            project.gpu.limited_access(),
        ))
    });
    let _shown = [
        a_registered_texture(&one.sandbox, "one-shown", SIDE),
        a_registered_texture(&other.sandbox, "other-shown", SIDE),
    ];
    let one_kept = one.declare_ok(a_chain_into(&one, "one-shown"));
    let other_kept = other.declare_ok(a_chain_into(&other, "other-shown"));
    let tick_the_other = |tick, color, expected| {
        let mut delta = a_delta_of(&other_kept, tick);
        with_the_color(&mut delta, &other_kept, 0, color);
        other.tick_ran(&delta);
        other.assert_every_pixel_of_is(
            "other-shown",
            expected,
            "its own color, inverted twice over",
        );
    };
    for tick in 1..=3 {
        let mut delta = a_delta_of(&one_kept, tick);
        with_the_color(&mut delta, &one_kept, 0, RED);
        one.tick_ran(&delta);
        tick_the_other(tick, GREEN, GREEN_RGBA);
        one.assert_every_pixel_of_is("one-shown", RED_RGBA, "its own color, inverted twice over");
        assert_eq!(transient_textures_held(&one), 2);
    }

    release_everything_a_torn_down_helper_held(&one.sandbox, &one.registry);
    assert_eq!(transient_textures_held(&other), 2);
    tick_the_other(4, BLUE, BLUE_RGBA);

    release_everything_a_torn_down_helper_held(&other.sandbox, &other.registry);
    assert_eq!(transient_textures_held(&other), 0);
}

/// Two nodes whose ticks one compile submits together each draw their own
/// picture through the textures they share, in one submission.
///
/// Fail-without-fix: record the second node's list as though the first had
/// not left the textures it did, and the validation layer reports their
/// layout.
#[test]
fn two_nodes_of_one_compile_draw_their_own_pictures_through_shared_textures() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("a_chain", 0), ("b_chain", 0)]);
    let nodes = ["a_chain", "b_chain"].map(|node| {
        let (helper, worker) = a_helper_and_its_worker(node, &project, |tick| tick);
        let helper = drawing_chains(helper);
        let shown = format!("{node}-shown");
        let texture = a_registered_texture(&helper.sandbox, &shown, SIDE);
        let kept = helper.declare_ok(a_chain_into(&helper, &shown));
        (helper, worker, shown, texture, kept)
    });
    let tick_both = |tick, colors: [[f32; 4]; 2]| {
        let mut colors = colors.into_iter();
        let both = nodes.each_ref().map(|(_, _, _, _, kept)| {
            let mut delta = a_delta_of(kept, tick);
            with_the_color(
                &mut delta,
                kept,
                0,
                colors.next().expect("a color for each node"),
            );
            let channel = kept.channel.clone().expect("a retained program's channel");
            send_on_a_thread(channel, delta)
        });
        project.compile_until_each_is_answered(&both, tick <= 2);
        for ticking in both {
            assert_it_ran(&ticking.join().expect("the tick is answered").1);
        }
    };
    let assert_each_shows = |expected: [[u8; 4]; 2]| {
        for ((helper, _, shown, ..), expected) in nodes.iter().zip(expected) {
            helper.assert_every_pixel_of_is(shown, expected, "its own color");
        }
    };
    for tick in 1..=3 {
        tick_both(tick, [RED, GREEN]);
    }
    assert_each_shows([RED_RGBA, GREEN_RGBA]);

    let host = nodes[0].0.sandbox.host_inner();
    let submissions_before = host.queue_submission_count();
    tick_both(4, [GREEN, BLUE]);
    assert_eq!(
        host.queue_submission_count() - submissions_before,
        1,
        "both lists go to the queue together"
    );
    assert_each_shows([GREEN_RGBA, BLUE_RGBA]);
    assert_eq!(transient_textures_held(&nodes[0].0), 2);
}
