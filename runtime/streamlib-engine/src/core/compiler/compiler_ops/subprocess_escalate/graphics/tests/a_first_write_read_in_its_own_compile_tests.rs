// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A member copying a surface another member of its compile is the first ever
//! to write runs in that compile, on the first tick the surface is written.

use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    ProjectWithNodesOnTheBeat, a_helper_and_its_worker, assert_it_ran, send_on_a_thread,
};
use super::retained_frame_program_under_test::{
    GREEN, GREEN_RGBA, RED, a_copy, a_delta_of, a_draw, a_draw_pass, a_fixed_square, a_program,
    a_registered_texture, a_surface, enabled_by, taking_its_color_per_frame, with_the_color,
};
use crate::core::context::TextureAccessLeft;
use crate::iceoryx2::FrameProgramPassEnableBits;

const SIDE: u32 = 16;

/// The enable bit of the one pass of each member's program.
const ITS_ONE_PASS: u32 = 0;

/// The producer's and the consumer's first two ticks run no pass, so each is
/// a member expected in the compile of the third, which writes the surface
/// for the first time and copies it.
///
/// Fail-without-fix: refuse a list for the state its images were in as it was
/// prepared, and the consumer's third tick is refused for a copy of what
/// nothing wrote.
#[test]
fn a_member_copying_a_surface_first_written_in_its_compile_runs() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("a_producer", 0), ("b_consumer", 0)]);
    let [(producer, _producers_worker), (consumer, _consumers_worker)] =
        ["a_producer", "b_consumer"]
            .map(|node| a_helper_and_its_worker(node, &project, |tick| tick));
    let first_written = a_registered_texture(&producer.sandbox, "first-written", SIDE);
    producer.sandbox.register_texture_left_as(
        "first-written",
        first_written.texture().clone(),
        TextureAccessLeft::never_written(),
    );
    let _copied = a_registered_texture(&consumer.sandbox, "copied", SIDE);
    let paints = producer.declare_ok(a_program(
        "paints",
        vec![a_surface("first-written")],
        vec![a_draw_pass(enabled_by(
            taking_its_color_per_frame(a_draw(
                &producer.paint,
                0,
                None,
                Some(RED),
                a_fixed_square(SIDE),
            )),
            ITS_ONE_PASS,
        ))],
        Vec::new(),
    ));
    let copies = consumer.declare_ok(a_program(
        "copies",
        vec![a_surface("first-written"), a_surface("copied")],
        vec![a_copy(0, 1, Some(ITS_ONE_PASS))],
        Vec::new(),
    ));
    let tick_both = |tick, enabled| {
        let mut painting = a_delta_of(&paints, tick);
        with_the_color(&mut painting, &paints, 0, GREEN);
        let both = [(&paints, painting), (&copies, a_delta_of(&copies, tick))].map(
            |(program, mut delta)| {
                delta.pass_enabled = enabled;
                let channel = program
                    .channel
                    .clone()
                    .expect("a retained program's reply names its channel");
                send_on_a_thread(channel, delta)
            },
        );
        while !both.iter().all(std::thread::JoinHandle::is_finished) {
            project
                .clock
                .frame_program_compile_point()
                .compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| tick <= 2);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        for ticking in both {
            assert_it_ran(&ticking.join().expect("the tick is answered").1);
        }
    };
    for tick in 1..=2 {
        tick_both(tick, FrameProgramPassEnableBits::NONE);
    }

    let compiled_before = project.clock.frame_program_compile_point().counted();
    tick_both(3, FrameProgramPassEnableBits::ALL);
    let compiled_after = project.clock.frame_program_compile_point().counted();
    assert_eq!(
        (
            compiled_after.compiles - compiled_before.compiles,
            compiled_after.ticks_compiled - compiled_before.ticks_compiled,
        ),
        (1, 2),
        "both ticks are of one compile"
    );
    consumer.assert_every_pixel_of_is("copied", GREEN_RGBA, "the producer's first picture");
}
