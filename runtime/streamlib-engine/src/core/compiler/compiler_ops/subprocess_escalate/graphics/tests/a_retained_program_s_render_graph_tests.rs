// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The render graph a retained program's ticks run: a pass whose writes
//! nothing reads left out, and the rest answered for by their own places.

use super::a_retained_program_s_batches_tests::read_until_no_list_runs;
use super::retained_frame_program_under_test::{
    BLUE, BLUE_RGBA, GREEN, HelperDeclaringPrograms, a_delta_of, a_draw, a_draw_pass,
    a_drawn_sampled_and_copied_shape, a_fixed_square, a_program, a_registered_texture, a_surface,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestFrameProgramResource, EscalateRequestTextureHeldByTheEngine,
};
use crate::iceoryx2::FrameProgramTickAnswered;

const SIDE: u32 = 64;

/// The place of each pass `helper` answered a GPU time for of tick 1 of a
/// program, the ticks after it `tick_again` runs carrying them.
fn passes_timed_in_the_first_tick(
    helper: &HelperDeclaringPrograms,
    first: &FrameProgramTickAnswered,
    tick_again: impl Fn(u64) -> FrameProgramTickAnswered,
) -> Vec<u16> {
    let mut carried = first.gpu_times_carried().to_vec();
    for tick in 2..=4 {
        if carried.iter().any(|time| time.tick == 1) {
            break;
        }
        read_until_no_list_runs(helper);
        carried.extend_from_slice(tick_again(tick).gpu_times_carried());
    }
    carried
        .iter()
        .filter(|time| time.tick == 1 && !time.is_of_the_whole_tick())
        .map(|time| time.pass)
        .collect()
}

/// A draw into a transient no pass samples is left out: it answers no GPU
/// time, and the pass after it answers its own under its own place.
///
/// Fail-without-fix: run the draw, and it answers a time too; name the times
/// in the order they were recorded, and the pass after it answers for it.
#[test]
fn a_pass_whose_writes_nothing_reads_answers_no_gpu_time() {
    let helper = HelperDeclaringPrograms::of_the_node("culled_pass_node");
    let _seen = a_registered_texture(&helper.sandbox, "culled-seen", SIDE);
    let kept = helper.declare_ok(a_program(
        "culled pass",
        vec![
            EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
                name: "culled-scratch".to_string(),
                shape: a_drawn_sampled_and_copied_shape(a_fixed_square(SIDE)),
            }),
            a_surface("culled-seen"),
        ],
        vec![
            a_draw_pass(a_draw(
                &helper.paint,
                0,
                None,
                Some(GREEN),
                a_fixed_square(SIDE),
            )),
            a_draw_pass(a_draw(
                &helper.paint,
                1,
                None,
                Some(BLUE),
                a_fixed_square(SIDE),
            )),
        ],
        Vec::new(),
    ));

    let first = helper.tick_ran(&a_delta_of(&kept, 1));
    let timed = passes_timed_in_the_first_tick(&helper, &first, |tick| {
        helper.tick_ran(&a_delta_of(&kept, tick))
    });

    helper.assert_every_pixel_of_is("culled-seen", BLUE_RGBA, "the pass that runs drew");
    let the_queue_writes_timestamps = helper
        .sandbox
        .host_inner()
        .create_command_recorder("culled pass timing support")
        .and_then(|mut recorder| recorder.time_each_recording_on_the_gpu())
        .expect("whether the queue writes timestamps");
    let expected: &[u16] = if the_queue_writes_timestamps {
        &[1]
    } else {
        &[]
    };
    assert_eq!(timed, expected, "only the pass that ran is timed");
}
