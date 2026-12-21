// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A retained frame program ticked over its shared-memory channel: the
//! declaration's reply names the channel, each delta the helper publishes on
//! it is run by the bridge's frame program worker and answered on it, and
//! no tick travels the helper's socket.

use std::sync::Arc;

use super::retained_frame_program_under_test::{
    BLUE, BLUE_RGBA, GREEN, GREEN_RGBA, HelperDeclaringPrograms, RED, RED_RGBA, a_delta_of, a_draw,
    a_draw_pass, a_fixed_square, a_program, a_registered_texture, a_surface,
    taking_its_color_per_frame, with_the_color,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_bridge::{
    FrameProgramTicksOfOneNode, FrameProgramWorkerUnderTest, LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
    the_engines_frame_program_tick, the_helpers_side_of,
};
use crate::core::context::{
    ProjectClock, ProjectClockSpec, RenderSubmissionsOfOneNode, machine_monotonic_now_ns,
};
use crate::iceoryx2::{FrameProgramTickOutcome, Iceoryx2Node};

const SIDE: u32 = 16;

/// A helper of the node `node` whose registry creates its frame program
/// channel at its first retained declaration, starting the worker ticking
/// each delta handed over on it against that registry.
fn a_helper_and_its_frame_program_worker(
    node: &str,
) -> (HelperDeclaringPrograms, FrameProgramWorkerUnderTest) {
    a_helper_and_its_frame_program_worker_publishing_its_ticks_through(node, None)
}

/// [`a_helper_and_its_frame_program_worker`], each tick that runs published
/// through `render_submissions`.
fn a_helper_and_its_frame_program_worker_publishing_its_ticks_through(
    node: &str,
    render_submissions: Option<RenderSubmissionsOfOneNode>,
) -> (HelperDeclaringPrograms, FrameProgramWorkerUnderTest) {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let worker = FrameProgramWorkerUnderTest::of_the_registry_ticking_through(
        Arc::clone(&registry),
        the_engines_frame_program_tick(
            sandbox.clone(),
            Arc::downgrade(&registry),
            render_submissions,
            FrameProgramTicksOfOneNode {
                node_run_id: node.to_string(),
                project_clock: None,
            },
        ),
    );
    (
        HelperDeclaringPrograms::of_the_node_keeping_its_handles_in(node, sandbox, registry),
        worker,
    )
}

/// Each tick published on the channel the declaration's reply names draws
/// the color its delta carries, answered on the channel; a delta naming an
/// epoch the program never ran is answered stale, naming the one it runs;
/// and the helper's socket carries none of it.
///
/// Red without the names in the reply: the helper has no channel to open.
/// Red without the worker answering: each tick's wait runs out.
#[test]
fn a_retained_program_ticked_over_its_channel_draws_what_each_delta_carries() {
    let (helper, worker) = a_helper_and_its_frame_program_worker("channel_node");
    let _target = a_registered_texture(&helper.sandbox, "ticked-over-the-channel", SIDE);
    let retained = helper.declare_ok(a_program(
        "scene",
        vec![a_surface("ticked-over-the-channel")],
        vec![a_draw_pass(taking_its_color_per_frame(a_draw(
            &helper.paint,
            0,
            None,
            Some(RED),
            a_fixed_square(SIDE),
        )))],
        Vec::new(),
    ));
    let channel = the_helpers_side_of(
        retained
            .channel
            .clone()
            .expect("a retained program's reply names its channel"),
    );

    for (tick, (color, rgba)) in [(RED, RED_RGBA), (GREEN, GREEN_RGBA), (BLUE, BLUE_RGBA)]
        .into_iter()
        .enumerate()
    {
        let tick = tick as u64 + 1;
        let answered = channel
            .send_a_delta_and_wait_for_its_answer(
                |delta| {
                    *delta = *a_delta_of(&retained, tick);
                    with_the_color(delta, &retained, 0, color);
                },
                LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
            )
            .expect("the worker answers the tick");
        assert!(
            matches!(
                answered.outcome(),
                Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed)
            ),
            "tick {tick} ran: {answered:?}"
        );
        assert_eq!(answered.tick, tick);
        helper.assert_every_pixel_of_is(
            "ticked-over-the-channel",
            rgba,
            "the tick draws the color its delta carries",
        );
    }

    let stale = channel
        .send_a_delta_and_wait_for_its_answer(
            |delta| {
                *delta = *a_delta_of(&retained, 4);
                delta.epoch = retained.epoch + 1;
            },
            LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
        )
        .expect("the worker answers the stale tick");
    assert_eq!(stale.outcome(), Some(FrameProgramTickOutcome::StaleEpoch));
    assert_eq!(stale.current_epoch, retained.epoch);
    helper.assert_every_pixel_of_is(
        "ticked-over-the-channel",
        BLUE_RGBA,
        "a stale delta draws nothing",
    );
    worker.assert_the_helpers_socket_carried_nothing();
}

/// Each tick the render's program runs reaches its project's helpers as a
/// render submission, sent no earlier than the tick's delta and answered by
/// the time its answer arrives; a stale tick submits nothing.
///
/// Fail-without-fix: the worker publishes no tick, and a helper reads no
/// render submission at all.
#[test]
fn each_tick_a_retained_program_runs_reaches_the_projects_helpers_as_a_render_submission() {
    let service_name = format!(
        "streamlib-test/project-clock/{}",
        crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix()
    );
    let clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let board = Iceoryx2Node::for_this_test_process()
        .create_project_clock_board(&service_name, clock.published())
        .expect("the engine creates its project's clock board");
    let clock = Arc::new(clock.published_on(board));
    let helpers_reader = Iceoryx2Node::for_this_test_process()
        .open_project_clock_board_reader(&service_name)
        .expect("a helper opens the board its engine named");
    let (helper, _worker) = a_helper_and_its_frame_program_worker_publishing_its_ticks_through(
        "rendering_node",
        Some(RenderSubmissionsOfOneNode::of_a_node_on(Arc::clone(&clock))),
    );
    let _target = a_registered_texture(&helper.sandbox, "a-render-submitting", SIDE);
    let retained = helper.declare_ok(a_program(
        "scene",
        vec![a_surface("a-render-submitting")],
        vec![a_draw_pass(a_draw(
            &helper.paint,
            0,
            None,
            Some(RED),
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ));
    let channel = the_helpers_side_of(
        retained
            .channel
            .clone()
            .expect("a retained program's reply names its channel"),
    );

    for tick in 1..=3u64 {
        let sent_at = machine_monotonic_now_ns();
        channel
            .send_a_delta_and_wait_for_its_answer(
                |delta| *delta = *a_delta_of(&retained, tick),
                LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
            )
            .expect("the worker answers the tick");
        let answered_by = machine_monotonic_now_ns();
        let read = helpers_reader.read_the_render_submissions();
        assert_eq!(read.submissions_published, tick);
        assert!(
            (sent_at..=answered_by).contains(&read.newest_submitted_at_machine_ns),
            "tick {tick} went between its delta and its answer: {read:?}"
        );
        assert!(read.gpu_free_of_the_renders_at_machine_ns >= read.newest_submitted_at_machine_ns);
        assert!(read.frames_in_flight_at_the_newest <= 2, "{read:?}");
    }

    channel
        .send_a_delta_and_wait_for_its_answer(
            |delta| {
                *delta = *a_delta_of(&retained, 4);
                delta.epoch = retained.epoch + 1;
            },
            LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
        )
        .expect("the worker answers the stale tick");
    assert_eq!(
        helpers_reader
            .read_the_render_submissions()
            .submissions_published,
        3,
        "a stale tick submits nothing"
    );
}
