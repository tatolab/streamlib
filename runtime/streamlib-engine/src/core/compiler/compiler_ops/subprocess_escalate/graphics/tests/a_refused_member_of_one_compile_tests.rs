// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A member whose pass list the render graph compile refuses is refused
//! alone: the other members of its compile are submitted and draw.

use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    MemberOnTheBeat, a_helper_and_its_worker, a_stepped_clock_with_on_its_beat, assert_it_ran,
    send_on_a_thread,
};
use super::retained_frame_program_under_test::{
    BLUE, BLUE_RGBA, GREEN, GREEN_RGBA, RED, YELLOW_RGBA, a_copy, a_delta_of, a_draw, a_draw_pass,
    a_drawn_sampled_and_copied_shape, a_fixed_square, a_program, a_registered_texture, a_surface,
    enabled_by, of_the_extent, refusal_of, taking_its_color_per_frame, with_the_color,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestExtent, EscalateRequestFrameProgramResource,
    EscalateRequestTextureHeldByTheEngine,
};
use crate::iceoryx2::{FrameProgramPassEnableBits, FrameProgramTickRefusal};

const SIDE: u32 = 16;

/// The enable bit of the draw painting the transient.
const PAINT_THE_TRANSIENT: u32 = 0;

/// The refused member, at an extent its transient was never written at, copies
/// the transient without the draw painting it, and a copy of what nothing
/// wrote is refused by the compile. The other
/// member's tick of the same compile draws its picture in the one submission
/// the compile makes, and the refused member's next tick, painting the
/// transient first, draws.
///
/// Fail-without-fix: refuse every list of the compile with the one refused,
/// and the other member draws nothing.
#[test]
fn a_member_the_compile_refuses_leaves_the_others_picture_as_they_drew_it() {
    let project_clock = a_stepped_clock_with_on_its_beat(&[("a_draws", 0), ("b_refused", 0)]);
    let draws = MemberOnTheBeat::of("a_draws", &project_clock);
    let (helper, _worker) = a_helper_and_its_worker("b_refused", &project_clock, |tick| tick);
    let _seen = a_registered_texture(&helper.sandbox, "b_refused-target", SIDE);
    let mut program = a_program(
        "reads a transient",
        vec![
            EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
                name: "painted-then-read".to_string(),
                shape: a_drawn_sampled_and_copied_shape(of_the_extent(0)),
            }),
            a_surface("b_refused-target"),
            EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
                name: "its-copy".to_string(),
                shape: a_drawn_sampled_and_copied_shape(of_the_extent(0)),
            }),
        ],
        vec![
            a_draw_pass(enabled_by(
                taking_its_color_per_frame(a_draw(
                    &helper.paint,
                    0,
                    None,
                    Some(RED),
                    of_the_extent(0),
                )),
                PAINT_THE_TRANSIENT,
            )),
            a_copy(0, 2, None),
            a_draw_pass(a_draw(
                &helper.invert,
                1,
                Some(2),
                None,
                a_fixed_square(SIDE),
            )),
        ],
        Vec::new(),
    );
    program.extent = Some(EscalateRequestExtent {
        width: SIDE,
        height: SIDE,
    });
    let retained = helper.declare_ok(program);
    let channel = retained
        .channel
        .clone()
        .expect("a retained program's reply names its channel");
    let tick_the_refused = |tick, side, enabled| {
        let mut delta = a_delta_of(&retained, tick);
        delta.extent = [side, side];
        delta.pass_enabled = enabled;
        with_the_color(&mut delta, &retained, 0, BLUE);
        send_on_a_thread(channel.clone(), delta)
    };
    let tick_both = |tick, color, side, enabled| {
        let both = [
            draws.tick_on_its_thread(tick, color),
            tick_the_refused(tick, side, enabled),
        ];
        while !both.iter().all(std::thread::JoinHandle::is_finished) {
            project_clock
                .frame_program_compile_point()
                .compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| tick <= 2);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        both.map(|ticking| ticking.join().expect("the tick is answered").1)
    };
    for tick in 1..=2 {
        for answered in tick_both(tick, RED, SIDE, FrameProgramPassEnableBits::ALL) {
            assert_it_ran(&answered);
        }
    }

    let host = draws.helper.sandbox.host_inner();
    let compiled_before = project_clock.frame_program_compile_point().counted();
    let submissions_before = host.queue_submission_count();
    let [drawn, refused] = tick_both(3, GREEN, SIDE * 2, FrameProgramPassEnableBits::NONE);
    let compiled_after = project_clock.frame_program_compile_point().counted();
    assert_it_ran(&drawn);
    assert_eq!(
        refusal_of(&refused),
        Some(FrameProgramTickRefusal::RunRefused)
    );
    assert_eq!(
        (
            compiled_after.compiles - compiled_before.compiles,
            compiled_after.ticks_compiled - compiled_before.ticks_compiled,
            host.queue_submission_count() - submissions_before,
        ),
        (1, 2, 1),
        "both ticks are of one compile, which submits once"
    );
    draws.helper.assert_every_pixel_of_is(
        &draws.surface_id,
        GREEN_RGBA,
        "the member draws its tick",
    );

    for answered in tick_both(4, BLUE, SIDE * 2, FrameProgramPassEnableBits::ALL) {
        assert_it_ran(&answered);
    }
    draws
        .helper
        .assert_every_pixel_of_is(&draws.surface_id, BLUE_RGBA, "the member draws on");
    helper.assert_every_pixel_of_is(
        "b_refused-target",
        YELLOW_RGBA,
        "the refused member's next tick draws",
    );
}
