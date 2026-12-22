// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib::sdk::context::{ProjectClock, ProjectClockSpec};
use streamlib::sdk::execution::continuous_schedule::{WhatTheTickCounts, run_on_a_tick};
use streamlib::sdk::iceoryx2::Iceoryx2Node;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_within_the_socket_path_budget;

use super::*;

/// What `ctx.tick.time_ns` reads off `board` in a run due at the pace time
/// `pace_ns`, before and after `meanwhile` happens to the clock.
fn time_ns_read_before_and_after(
    board: &ProjectClockBoardReader,
    pace_ns: i64,
    meanwhile: impl FnOnce(),
) -> (i64, i64) {
    let tick = TickOfARun {
        index: pace_ns,
        pace_ns,
        dt_ns: 0,
        ticks_skipped: 0,
        counts: WhatTheTickCounts::TheProjectsBeat,
    };
    run_on_a_tick(tick, || {
        let read = || {
            PythonTickOfARun::of_the_run_in_progress_on(Some(board))
                .expect("a run on a tick is in progress")
                .time_ns()
        };
        let before = read();
        meanwhile();
        (before, read())
    })
}

/// A run due while project time is held reads where it was held, one read after
/// the release reads no earlier, and no hold or release while a run goes on
/// changes what it reads.
///
/// Fail-without-fix: read the pace time, and a held project's nodes go on
/// moving; work it out at each read, and two of one run disagree.
#[test]
fn a_run_reads_one_project_time_across_a_hold_and_its_release() {
    let domain = a_temporary_directory_within_the_socket_path_budget().expect("an iceoryx2 domain");
    let node = Iceoryx2Node::new(domain.path(), "held-tick-test").expect("an iceoryx2 node");
    let clock = ProjectClock::starting_at(ProjectClockSpec::real(), 1_000);
    let board = node
        .create_project_clock_board("held-tick-test-board", clock.published())
        .expect("a board");
    let reader = node
        .open_project_clock_board_reader("held-tick-test-board")
        .expect("a reader");
    let clock = clock.published_on(board);

    let held_as_it_ran = time_ns_read_before_and_after(&reader, 3_000, || {
        clock.hold_where_it_stands_at(4_000);
    });
    assert_eq!(held_as_it_ran, (3_000, 3_000));

    let released_as_it_ran = time_ns_read_before_and_after(&reader, 9_000, || {
        clock.carry_on_from_where_it_was_held_at(10_000);
    });
    assert_eq!(released_as_it_ran, (4_000, 4_000));

    let due_in_the_hold_and_run_after_it = time_ns_read_before_and_after(&reader, 9_990, || {});
    assert_eq!(due_in_the_hold_and_run_after_it, (4_000, 4_000));
    let due_after_it = time_ns_read_before_and_after(&reader, 12_000, || {});
    assert_eq!(due_after_it, (6_000, 6_000));
}
