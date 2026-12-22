// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wait of a project's step coordinator ends as soon as a node makes
//! progress in its step, whether the node runs in the engine or in a helper.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::iceoryx2::{
    HelperProcessLossCountBoardWriter, Iceoryx2Node,
    a_loss_count_board_and_its_helpers_writer_for_this_test_process,
};

/// Longer than any wait here lasts, unless nothing woke it.
const NOTHING_WOKE_THE_WAIT: Duration = Duration::from_secs(20);

/// A wait ended by a wake is over well within this.
const A_WAKE_ENDS_THE_WAIT_WITHIN: Duration = Duration::from_secs(5);

/// How long a node works before it notes progress, so the coordinator waits
/// by then.
const THE_NODE_WORKS_FOR: Duration = Duration::from_millis(50);

/// A stepped project's clock on a board, and that board's service name.
fn a_stepped_clock_on_a_board() -> (Arc<ProjectClock>, String) {
    let board_service_name = format!(
        "streamlib-test/project-clock/{}",
        crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix()
    );
    let clock = ProjectClock::starting_now(ProjectClockSpec::Stepped {
        step_ns: 1_000_000,
        pace: None,
        stop_after_steps: None,
    });
    let board = Iceoryx2Node::for_this_test_process()
        .create_project_clock_board(&board_service_name, clock.published())
        .expect("the engine creates its project's clock board");
    (Arc::new(clock.published_on(board)), board_service_name)
}

/// How long the coordinator waits for a note past the first `notes_seen` while
/// `a_node_makes_progress` runs on another thread.
fn the_coordinator_waits_while(
    clock: &ProjectClock,
    notes_seen: u64,
    a_node_makes_progress: impl FnOnce() + Send,
) -> Duration {
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(THE_NODE_WORKS_FOR);
            a_node_makes_progress();
        });
        let waiting_since = Instant::now();
        clock.wait_for_step_progress_after(notes_seen, NOTHING_WOKE_THE_WAIT);
        waiting_since.elapsed()
    })
}

/// A helper's writer that wakes the coordinator of the project whose clock
/// board is named `board_service_name`, with what it writes on.
fn a_helper_waking_the_coordinator_of(
    board_service_name: &str,
) -> (Arc<HelperProcessLossCountBoardWriter>, impl Sized + use<>) {
    let (loss_count_board, writer, helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    writer.wake_the_step_coordinator_through(
        helper_node
            .open_project_step_progress_notifier(board_service_name)
            .expect("the helper opens the event beside its project's clock board"),
    );
    (writer, (loss_count_board, helper_node))
}

#[test]
fn a_helpers_callback_returning_ends_the_coordinators_wait() {
    let (clock, board_service_name) = a_stepped_clock_on_a_board();
    let (writer, _held) = a_helper_waking_the_coordinator_of(&board_service_name);
    writer.note_a_callback_started();

    let waited = the_coordinator_waits_while(&clock, 0, || {
        writer.note_a_callback_returned(Some(0));
    });

    assert!(
        waited < A_WAKE_ENDS_THE_WAIT_WITHIN,
        "the coordinator waited {waited:?} past a helper finishing its step"
    );
}

#[test]
fn a_helper_taking_its_depth_ends_the_coordinators_wait() {
    let (clock, board_service_name) = a_stepped_clock_on_a_board();
    let (writer, _held) = a_helper_waking_the_coordinator_of(&board_service_name);

    let waited = the_coordinator_waits_while(&clock, 0, || writer.note_it_waits_at_depth(1));

    assert!(
        waited < A_WAKE_ENDS_THE_WAIT_WITHIN,
        "the coordinator waited {waited:?} past a helper taking its depth"
    );
}

#[test]
fn an_engine_nodes_progress_ends_the_coordinators_wait_on_a_board_helpers_read() {
    let (clock, _) = a_stepped_clock_on_a_board();

    let waited = the_coordinator_waits_while(&clock, 0, || clock.note_step_progress());

    assert!(
        waited < A_WAKE_ENDS_THE_WAIT_WITHIN,
        "the coordinator waited {waited:?} past an engine node's progress"
    );
}

#[test]
fn progress_made_before_the_coordinator_waits_is_not_missed() {
    let (clock, board_service_name) = a_stepped_clock_on_a_board();
    let (writer, _held) = a_helper_waking_the_coordinator_of(&board_service_name);

    clock.note_step_progress();
    let waiting_since = Instant::now();
    let notes = clock.wait_for_step_progress_after(0, NOTHING_WOKE_THE_WAIT);
    assert_eq!(notes, 1);

    writer.note_a_callback_started();
    writer.note_a_callback_returned(Some(0));
    clock.wait_for_step_progress_after(notes, NOTHING_WOKE_THE_WAIT);

    let waited = waiting_since.elapsed();
    assert!(
        waited < A_WAKE_ENDS_THE_WAIT_WITHIN,
        "the coordinator waited {waited:?} for progress made before it waited"
    );
}

#[test]
fn a_wake_already_taken_ends_no_later_wait() {
    let (clock, board_service_name) = a_stepped_clock_on_a_board();
    let (writer, _held) = a_helper_waking_the_coordinator_of(&board_service_name);
    writer.note_a_callback_started();
    writer.note_a_callback_returned(Some(0));
    clock.wait_for_step_progress_after(0, NOTHING_WOKE_THE_WAIT);

    let waiting_since = Instant::now();
    clock.wait_for_step_progress_after(0, THE_NODE_WORKS_FOR);

    assert!(
        waiting_since.elapsed() >= THE_NODE_WORKS_FOR,
        "a wake the coordinator had taken ended its next wait"
    );
}
