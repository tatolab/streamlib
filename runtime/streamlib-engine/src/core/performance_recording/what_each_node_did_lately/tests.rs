// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use uuid::Uuid;

use super::{HowASubmissionEnded, MOST_RUNS_KEPT, ProjectTickOfARun, WhatEachNodeDidLately};
use crate::core::context::{ProjectClock, ProjectClockSpec};
use crate::core::execution::continuous_schedule::run_on_a_tick;
use crate::core::media_clock::MediaClock;
use crate::core::performance_recording::finished_node_run::{
    MeasuredNodeRun, TickOfARecordedRun, WhatARecordedTickCounts, WhereARunRan,
};
use crate::core::performance_recording::performance_recorder_of_one_project::{
    PerformanceRecorderOfOneProject, RowOfANodeInRecordings,
};
use crate::core::performance_recording::tests::beat_tick;
use crate::core::performance_recording::{
    QueueARecordedPassRanOn, WhenGraphicsPassesRan, WhetherTheCardTimesASubmission,
};
use crate::iceoryx2::a_loss_count_board_and_its_helpers_writer_for_this_test_process;

const RENDER: RowOfANodeInRecordings = RowOfANodeInRecordings(0);
const LOOK: RowOfANodeInRecordings = RowOfANodeInRecordings(1);
const MS: u64 = 1_000_000;
const A_TICK_NS: u64 = 16_666_667;

fn tick(index: i64) -> TickOfARecordedRun {
    TickOfARecordedRun {
        index,
        counts: WhatARecordedTickCounts::TheProjectsBeat,
        beat_epoch: 2,
    }
}

fn of_the_project(index: i64) -> ProjectTickOfARun {
    ProjectTickOfARun {
        index,
        beat_epoch: 2,
    }
}

fn a_run(began_at_ns: u64, elapsed_ns: u64, tick: Option<TickOfARecordedRun>) -> MeasuredNodeRun {
    MeasuredNodeRun {
        began_at_ns,
        elapsed_ns,
        thread_processor_time_ns: Some(elapsed_ns / 2),
        tick,
        ran_on: WhereARunRan::default(),
        ticks_skipped: 0,
    }
}

fn milliseconds_between(finished_at_ns: &[u64]) -> Vec<f64> {
    finished_at_ns
        .windows(2)
        .map(|pair| ((pair[1] - pair[0]) as f64 / 100_000.0).round() / 10.0)
        .collect()
}

/// The node's graphics work on tick 5 takes longer than the others', so its picture is late though
/// its run was not.
#[test]
fn a_long_gap_between_pictures_is_at_the_tick_whose_graphics_finished_late() {
    let lately = WhatEachNodeDidLately::default();
    let one_second = 1_000 * MS;
    let mut the_one_before_finished_at_ns = 0;
    for index in 0..10 {
        let began_at_ns = one_second + index as u64 * A_TICK_NS;
        lately.note_a_submission_about_to_be_made(RENDER, Some(tick(index)), began_at_ns);
        lately.note_a_run(RENDER, a_run(began_at_ns, 2 * MS, Some(tick(index))));
        let graphics_took_ns = if index == 5 {
            33 * MS + 333_333
        } else {
            10 * MS
        };
        // The card runs one tick's work after another's, so those after a long one bunch up.
        let finished_at_ns =
            (began_at_ns + graphics_took_ns).max(the_one_before_finished_at_ns + MS);
        the_one_before_finished_at_ns = finished_at_ns;
        lately.note_a_submission_is_over(
            RENDER,
            Some(tick(index)),
            0,
            HowASubmissionEnded::Timed {
                finished_at_ns,
                took_ns: graphics_took_ns,
            },
        );
    }
    let finished = lately.pictures_of(RENDER, 0, one_second + 500 * MS);
    assert_eq!(finished.of_its_first_runs, 10);
    let finished_at_ns: Vec<_> = finished
        .pictures
        .iter()
        .map(|picture| picture.finished_at_ns)
        .collect();
    let gaps = milliseconds_between(&finished_at_ns);
    let longest = gaps
        .iter()
        .position(|gap| *gap == gaps.iter().copied().fold(0.0, f64::max))
        .unwrap();
    assert_eq!(gaps[longest], 40.0, "{gaps:?}");
    assert_eq!(finished.pictures[longest + 1].tick, Some(of_the_project(5)));
    assert!(
        lately
            .pictures_of(RENDER, 10, one_second + 500 * MS)
            .pictures
            .is_empty(),
        "none is told twice"
    );
}

#[test]
fn a_picture_waits_for_its_graphics_and_so_do_those_after_it() {
    let lately = WhatEachNodeDidLately::default();
    let now_ns = 10_000 * MS;
    for index in 0..3 {
        lately.note_a_submission_about_to_be_made(RENDER, Some(tick(index)), now_ns);
        lately.note_a_run(RENDER, a_run(now_ns, MS, Some(tick(index))));
    }
    let done = |index, finished_at_ns| {
        lately.note_a_submission_is_over(
            RENDER,
            Some(tick(index)),
            0,
            HowASubmissionEnded::Timed {
                finished_at_ns,
                took_ns: MS,
            },
        );
    };
    done(0, now_ns + 5 * MS);
    done(2, now_ns + 9 * MS);
    let first = lately.pictures_of(RENDER, 0, now_ns + 10 * MS);
    assert_eq!((first.pictures.len(), first.of_its_first_runs), (1, 1));
    done(1, now_ns + 7 * MS);
    let rest = lately.pictures_of(RENDER, first.of_its_first_runs, now_ns + 10 * MS);
    assert_eq!(
        rest.pictures
            .iter()
            .map(|picture| picture.finished_at_ns - now_ns)
            .collect::<Vec<_>>(),
        [7 * MS, 9 * MS]
    );
}

/// A run whose submission is made only once it ended, with those of the nodes after it, is not a
/// picture finished as it ends.
#[test]
fn a_run_of_a_node_that_does_graphics_work_waits_for_a_submission_made_after_it() {
    let lately = WhatEachNodeDidLately::default();
    let now_ns = 10_000 * MS;
    lately.note_a_submission_about_to_be_made(RENDER, Some(tick(0)), now_ns);
    lately.note_a_run(RENDER, a_run(now_ns, MS, Some(tick(0))));
    lately.note_a_submission_is_over(
        RENDER,
        Some(tick(0)),
        0,
        HowASubmissionEnded::Timed {
            finished_at_ns: now_ns + 2 * MS,
            took_ns: MS,
        },
    );
    lately.note_a_run(RENDER, a_run(now_ns + 16 * MS, MS, Some(tick(1))));
    let soon = lately.pictures_of(RENDER, 0, now_ns + 20 * MS);
    assert_eq!(soon.of_its_first_runs, 1);
    let later = lately.pictures_of(RENDER, 1, now_ns + 600 * MS);
    assert_eq!(later.pictures[0].finished_at_ns, now_ns + 17 * MS);
}

#[test]
fn a_picture_the_card_told_no_times_of_is_counted_and_one_that_submitted_nothing_ends_with_its_run()
{
    let lately = WhatEachNodeDidLately::default();
    let now_ns = 10_000 * MS;
    for (index, ended) in [
        (0, HowASubmissionEnded::Untimed),
        (1, HowASubmissionEnded::RanNothing),
    ] {
        lately.note_a_submission_about_to_be_made(RENDER, Some(tick(index)), now_ns);
        lately.note_a_run(RENDER, a_run(now_ns, MS, Some(tick(index))));
        lately.note_a_submission_is_over(RENDER, Some(tick(index)), 0, ended);
    }
    let finished = lately.pictures_of(RENDER, 0, now_ns + 1_000 * MS);
    assert_eq!(finished.untimed, 1);
    assert_eq!(finished.pictures.len(), 1);
    assert_eq!(finished.pictures[0].finished_at_ns, now_ns + MS);
    assert_eq!(
        lately.what_ran_in(of_the_project(0))[0].graphics_time_ns,
        None
    );
}

#[test]
fn a_tick_tells_what_every_node_that_ran_in_it_did_and_no_node_on_an_interval_of_its_own() {
    let lately = WhatEachNodeDidLately::default();
    let its_own = TickOfARecordedRun {
        counts: WhatARecordedTickCounts::AnIntervalOfItsOwn,
        ..tick(7)
    };
    lately.note_a_run(LOOK, a_run(5 * MS, 4 * MS, Some(tick(7))));
    lately.note_a_run(LOOK, a_run(20 * MS, 6 * MS, Some(tick(8))));
    lately.note_a_run(RENDER, a_run(2 * MS, MS, Some(tick(7))));
    lately.note_a_run(RENDER, a_run(4 * MS, MS, Some(tick(7))));
    lately.note_a_run(RowOfANodeInRecordings(2), a_run(MS, MS, Some(its_own)));
    for took_ns in [3 * MS, 4 * MS] {
        lately.note_a_submission_about_to_be_made(RENDER, Some(tick(7)), MS);
        lately.note_a_submission_is_over(
            RENDER,
            Some(tick(7)),
            0,
            HowASubmissionEnded::Timed {
                finished_at_ns: 9 * MS,
                took_ns,
            },
        );
    }
    let did: Vec<_> = lately
        .what_ran_in(of_the_project(7))
        .into_iter()
        .map(|did| {
            (
                did.row,
                did.runs,
                did.began_at_ns / MS,
                did.took_ns / MS,
                did.processor_time_ns,
                did.graphics_time_ns,
            )
        })
        .collect();
    assert_eq!(
        did,
        [
            (RENDER, 2, 2, 2, Some(MS), Some(7 * MS)),
            (LOOK, 1, 5, 4, Some(2 * MS), None),
        ]
    );
    let of_another_epoch = ProjectTickOfARun {
        beat_epoch: 1,
        ..of_the_project(7)
    };
    assert_eq!(lately.what_ran_in(of_another_epoch), []);
}

/// Fail-without-fix: a node on an interval of its own was told its pictures as each was handed over,
/// as its submissions name no tick.
#[test]
fn a_run_on_no_tick_of_the_projects_is_finished_when_what_it_submitted_as_it_ran_is() {
    let lately = WhatEachNodeDidLately::default();
    let its_own = |index| TickOfARecordedRun {
        counts: WhatARecordedTickCounts::AnIntervalOfItsOwn,
        ..tick(index)
    };
    for (index, tick) in [(1, Some(its_own(1))), (2, None)] {
        let began_at_ns = index as u64 * 100 * MS;
        lately.note_a_submission_about_to_be_made(RENDER, tick, began_at_ns + MS);
        lately.note_a_run(RENDER, a_run(began_at_ns, 2 * MS, tick));
        assert!(
            lately
                .pictures_of(RENDER, index as u64 - 1, began_at_ns + 3 * MS)
                .pictures
                .is_empty(),
            "the card has it"
        );
        lately.note_a_submission_is_over(
            RENDER,
            tick,
            began_at_ns + MS,
            HowASubmissionEnded::Timed {
                finished_at_ns: began_at_ns + 30 * MS,
                took_ns: 20 * MS,
            },
        );
    }
    let finished = lately.pictures_of(RENDER, 0, 300 * MS);
    assert_eq!(
        finished
            .pictures
            .iter()
            .map(|picture| (picture.finished_at_ns / MS, picture.tick))
            .collect::<Vec<_>>(),
        [(130, None), (230, None)]
    );
}

#[test]
fn a_node_renamed_and_named_back_is_found_on_the_row_it_was_last_given() {
    let recorder = PerformanceRecorderOfOneProject::default();
    let node_uuid = Uuid::new_v4();
    let made_as = |node_name| recorder.row_of_the_node(&"run".into(), Some(node_uuid), node_name);
    let first = made_as("render");
    assert_ne!(made_as("draw"), first);
    assert_eq!(made_as("render"), first);
    assert_eq!(recorder.row_of_the_node_of(node_uuid), Some(first));
}

#[test]
fn what_is_a_minute_old_is_let_go_of_and_the_rest_told_once() {
    let lately = WhatEachNodeDidLately::default();
    let in_second = |second: u64| a_run(second * 1_000 * MS, MS, Some(tick(second as i64)));
    for second in 0..90 {
        lately.note_a_run(LOOK, in_second(second));
    }
    lately.let_go_of_what_is_old(90_000 * MS);
    let kept = lately.pictures_of(LOOK, 0, 90_000 * MS);
    assert_eq!(
        kept.pictures[0].tick,
        Some(of_the_project(30)),
        "a minute is kept"
    );
    assert_eq!(kept.of_its_first_runs, 90);
    lately.let_go_of_what_is_old(900_000 * MS);
    lately.note_a_run(LOOK, in_second(900));
    let since = lately.pictures_of(LOOK, kept.of_its_first_runs, 901_000 * MS);
    assert_eq!(since.pictures.len(), 1);

    for index in 0..MOST_RUNS_KEPT as u64 + 10 {
        lately.note_a_run(LOOK, a_run(index, 1, None));
    }
    assert_eq!(
        lately.pictures_of(LOOK, 0, 990_000 * MS).pictures.len(),
        MOST_RUNS_KEPT
    );
}

/// Fail-without-fix: neither a run in a process of its own nor the graphics work submitted for it
/// was kept unless the project was recorded.
#[test]
fn a_helpers_run_and_its_graphics_work_are_kept_though_the_project_is_not_recorded() {
    let recorder = PerformanceRecorderOfOneProject::default();
    let node_uuid = Uuid::new_v4();
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::real()));
    recorder.tell_the_helpers_reading(&project_clock);
    let row = recorder.row_of_the_node(&"render-1".into(), Some(node_uuid), "main/render");
    let (board, writer, _helper_node) =
        a_loss_count_board_and_its_helpers_writer_for_this_test_process(&[], &[]);
    let board = Arc::new(board);
    recorder.take_the_work_of_the_node_off(row, &board);

    let submission = recorder
        .run_graphics_work_is_for("render-1", Some(41))
        .expect("the project has a row for it")
        .about_to_submit()
        .submitted(WhetherTheCardTimesASubmission::ItDoes);
    run_on_a_tick(beat_tick(41), || {
        writer.record_a_run_of_its_node(&*project_clock, false, || ());
    });
    let began_at_ns = MediaClock::now().as_nanos() as u64;
    submission.record_its_passes(&WhenGraphicsPassesRan {
        what_each_draws: Vec::new(),
        queue: QueueARecordedPassRanOn::Graphics,
        names: vec!["shadows".into(), "lighting".into()],
        started_then_finished_at_ns: vec![began_at_ns, began_at_ns + 2 * MS, began_at_ns + 5 * MS],
        clocks_off_by_at_most_ns: 0,
        work_counted: Vec::new(),
        meshes_counted: Vec::new(),
        numbers_told: Vec::new(),
    });

    recorder.note_what_the_helpers_ran_lately();
    let finished = recorder.pictures_finished_since(node_uuid, None).finished;
    assert_eq!(finished.pictures.len(), 1);
    assert_eq!(finished.pictures[0].finished_at_ns, began_at_ns + 5 * MS);
    let of_its_tick = finished.pictures[0].tick.expect("a tick of the beat");
    assert_eq!(of_its_tick.index, 41);
    let ran = recorder.what_ran_lately_in(of_its_tick);
    assert_eq!(ran.len(), 1);
    let (did, ran_uuid, node) = &ran[0];
    assert_eq!((*ran_uuid, node.as_str()), (node_uuid, "main/render"));
    assert_eq!(did.graphics_time_ns, Some(5 * MS));

    recorder.tell_the_helpers_reading(&project_clock);
    assert!(
        recorder.what_ran_lately_in(of_its_tick).is_empty(),
        "a start counts its ticks anew"
    );
}
