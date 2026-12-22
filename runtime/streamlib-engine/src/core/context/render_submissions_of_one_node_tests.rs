// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::ProjectClock;
use super::render_submissions_of_one_node::*;
use crate::core::context::ProjectClockSpec;
use crate::iceoryx2::{Iceoryx2Node, ProjectClockBoardReader};
use streamlib_ipc_types::FrameProgramAnsweredGpuTime;
use streamlib_ipc_types::{FrameProgramTickAnswered, FrameProgramTickOutcome};

fn a_node_rendering_on_a_board_a_helper_reads() -> (
    RenderSubmissionsOfOneNode,
    ProjectClockBoardReader,
    Arc<ProjectClock>,
) {
    let service_name = format!(
        "streamlib-test/project-clock/{}",
        crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix()
    );
    let clock = ProjectClock::starting_at(ProjectClockSpec::real(), 1_000);
    let board = Iceoryx2Node::for_this_test_process()
        .create_project_clock_board(&service_name, clock.published())
        .expect("the engine creates its project's clock board");
    let clock = Arc::new(clock.published_on(board));
    let reader = Iceoryx2Node::for_this_test_process()
        .open_project_clock_board_reader(&service_name)
        .expect("a helper opens the board its engine named");
    (
        RenderSubmissionsOfOneNode::of_a_node_on(Arc::clone(&clock)),
        reader,
        clock,
    )
}

fn a_tick_answered(
    tick: u64,
    outcome: FrameProgramTickOutcome,
    whole_tick_gpu_ns_of_an_earlier_tick: Option<u64>,
) -> FrameProgramTickAnswered {
    let mut answered = FrameProgramTickAnswered::of(1, 1, tick, outcome);
    answered.frames_in_flight = 1;
    if let Some(gpu_ns) = whole_tick_gpu_ns_of_an_earlier_tick {
        answered.gpu_times[0] = FrameProgramAnsweredGpuTime::of_a_pass(tick - 1, 0, 1_000)
            .expect("a pass's place an answer names");
        answered.gpu_times[1] = FrameProgramAnsweredGpuTime::of_the_whole_tick(tick - 1, gpu_ns, 0);
        answered.gpu_times_count = 2;
    }
    answered
}

/// A helper reads when the render's tick went and when the GPU is expected to be free of it,
/// from the GPU's time on the render's tick before, which came back with this one's answer.
///
/// Fail-without-fix: a tick a frame program runs publishes nothing, and a helper reads no
/// render submission at all.
#[test]
fn each_tick_a_render_submits_reaches_the_helpers_with_when_the_gpu_is_free_of_it() {
    let (node, reader, _clock) = a_node_rendering_on_a_board_a_helper_reads();

    node.publish_the_tick_answered(
        &a_tick_answered(1, FrameProgramTickOutcome::Submitted, None),
        100_000_000,
        100_000_000,
    );
    node.publish_the_tick_answered(
        &a_tick_answered(2, FrameProgramTickOutcome::Submitted, Some(6_000_000)),
        116_000_000,
        116_000_000,
    );

    let read = reader.read_the_render_submissions();
    assert_eq!(read.submissions_published, 2);
    assert_eq!(read.newest_submitted_at_machine_ns, 116_000_000);
    assert_eq!(read.newest_render_cadence_ns, 16_000_000);
    assert_eq!(read.newest_gpu_execution_ns, 6_000_000);
    assert_eq!(read.gpu_free_of_the_renders_at_machine_ns, 122_000_000);
    assert_eq!(read.frames_in_flight_at_the_newest, 1);
}

#[test]
fn a_tick_dropped_or_refused_submits_nothing() {
    let (node, reader, _clock) = a_node_rendering_on_a_board_a_helper_reads();

    for outcome in [
        FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget,
        FrameProgramTickOutcome::Refused,
        FrameProgramTickOutcome::StaleEpoch,
    ] {
        node.publish_the_tick_answered(&a_tick_answered(1, outcome, Some(6_000_000)), 100, 100);
    }

    assert_eq!(
        reader.read_the_render_submissions().submissions_published,
        0
    );
}

#[test]
fn a_render_keeps_the_gpu_time_last_carried_until_another_comes_back() {
    let (node, reader, _clock) = a_node_rendering_on_a_board_a_helper_reads();

    node.publish_the_tick_answered(
        &a_tick_answered(2, FrameProgramTickOutcome::Submitted, Some(6_000_000)),
        100_000_000,
        100_000_000,
    );
    node.publish_the_tick_answered(
        &a_tick_answered(3, FrameProgramTickOutcome::Submitted, None),
        200_000_000,
        200_000_000,
    );

    let read = reader.read_the_render_submissions();
    assert_eq!(read.newest_gpu_execution_ns, 6_000_000);
    assert_eq!(read.gpu_free_of_the_renders_at_machine_ns, 206_000_000);
}

/// A tick the engine drops still carries the GPU's time on a tick of the render's before it.
///
/// Fail-without-fix: the dropped tick's answer is set aside whole, the GPU time it carried is
/// lost, and the render's next submission is expected to take no GPU time at all.
#[test]
fn a_tick_dropped_keeps_the_gpu_time_its_answer_carried_for_the_next_submission() {
    let (node, reader, _clock) = a_node_rendering_on_a_board_a_helper_reads();

    node.publish_the_tick_answered(
        &a_tick_answered(1, FrameProgramTickOutcome::Submitted, None),
        100_000_000,
        100_000_000,
    );
    node.publish_the_tick_answered(
        &a_tick_answered(
            2,
            FrameProgramTickOutcome::EveryOutputSlotHeld,
            Some(6_000_000),
        ),
        116_000_000,
        116_000_000,
    );
    node.publish_the_tick_answered(
        &a_tick_answered(3, FrameProgramTickOutcome::Submitted, None),
        132_000_000,
        132_000_000,
    );

    let read = reader.read_the_render_submissions();
    assert_eq!(
        read.submissions_published, 2,
        "the dropped tick submits nothing"
    );
    assert_eq!(read.newest_render_cadence_ns, 32_000_000);
    assert_eq!(read.newest_gpu_execution_ns, 6_000_000);
    assert_eq!(read.gpu_free_of_the_renders_at_machine_ns, 138_000_000);
}
