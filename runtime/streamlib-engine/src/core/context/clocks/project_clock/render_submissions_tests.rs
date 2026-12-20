// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::ProjectClock;
use super::render_submissions::*;
use streamlib_ipc_types::ProjectRenderSubmissionsBoardEntry;

fn a_submission_at(submitted_at_machine_ns: i64, gpu_execution_ns: i64) -> RenderSubmission {
    RenderSubmission {
        tick_began_at_machine_ns: submitted_at_machine_ns,
        submitted_at_machine_ns,
        render_cadence_ns: 16_000_000,
        gpu_execution_ns,
        frames_in_flight: 1,
        completed_before_its_answer: false,
    }
}

#[test]
fn a_submission_to_an_idle_gpu_frees_it_its_expected_time_after_it_went() {
    let published = render_submissions_after_one_more(
        ProjectRenderSubmissionsBoardEntry::default(),
        a_submission_at(100_000_000, 6_000_000),
    );
    assert_eq!(
        published,
        ProjectRenderSubmissionsBoardEntry {
            submissions_published: 1,
            newest_submitted_at_machine_ns: 100_000_000,
            newest_render_cadence_ns: 16_000_000,
            newest_gpu_execution_ns: 6_000_000,
            gpu_free_of_the_renders_at_machine_ns: 106_000_000,
            frames_in_flight_at_the_newest: 1,
            reserved: 0,
        }
    );
}

/// Two renders submitting at once, or one whose frames pile up, keep the GPU busy one after
/// the other.
///
/// Fail-without-fix: each submission frees the GPU its own time after it went, and a helper
/// starts its work while the GPU still runs the first.
#[test]
fn a_submission_behind_one_still_running_frees_the_gpu_after_both() {
    let first = render_submissions_after_one_more(
        ProjectRenderSubmissionsBoardEntry::default(),
        a_submission_at(100_000_000, 6_000_000),
    );
    let second = render_submissions_after_one_more(first, a_submission_at(102_000_000, 5_000_000));
    assert_eq!(second.gpu_free_of_the_renders_at_machine_ns, 111_000_000);
    assert_eq!(second.submissions_published, 2);
    assert_eq!(second.newest_submitted_at_machine_ns, 102_000_000);
}

#[test]
fn a_submission_the_engine_waited_for_has_freed_the_gpu_by_its_answer() {
    let published = render_submissions_after_one_more(
        ProjectRenderSubmissionsBoardEntry::default(),
        RenderSubmission {
            completed_before_its_answer: true,
            ..a_submission_at(100_000_000, 6_000_000)
        },
    );
    assert_eq!(published.gpu_free_of_the_renders_at_machine_ns, 100_000_000);
}

/// The engine waited for this submission, and one queue runs the renders' work in order, so
/// the GPU is free of every submission before it too.
///
/// Fail-without-fix: the GPU stays expected busy until an earlier submission's estimate, past
/// the answer, and a helper waits for, or skips a frame over, work already done.
#[test]
fn a_submission_the_engine_waited_for_frees_the_gpu_of_the_estimates_before_it() {
    let behind = render_submissions_after_one_more(
        ProjectRenderSubmissionsBoardEntry::default(),
        a_submission_at(100_000_000, 30_000_000),
    );
    let published = render_submissions_after_one_more(
        behind,
        RenderSubmission {
            tick_began_at_machine_ns: 105_000_000,
            completed_before_its_answer: true,
            ..a_submission_at(116_000_000, 6_000_000)
        },
    );
    assert_eq!(published.gpu_free_of_the_renders_at_machine_ns, 116_000_000);
}

/// Another render's submission went while the engine waited for this one, so it may have gone
/// to the queue after this one and still be on the GPU at this one's answer.
///
/// Fail-without-fix: the answer frees the GPU of the other render's work too, and a helper
/// starts its work while the GPU still runs it.
#[test]
fn a_submission_the_engine_waited_for_keeps_the_work_of_one_that_went_after_its_tick_began() {
    let went_after = render_submissions_after_one_more(
        ProjectRenderSubmissionsBoardEntry::default(),
        a_submission_at(116_000_000, 30_000_000),
    );
    let published = render_submissions_after_one_more(
        went_after,
        RenderSubmission {
            tick_began_at_machine_ns: 90_000_000,
            completed_before_its_answer: true,
            ..a_submission_at(120_000_000, 6_000_000)
        },
    );
    assert_eq!(published.gpu_free_of_the_renders_at_machine_ns, 146_000_000);
    assert_eq!(published.newest_submitted_at_machine_ns, 120_000_000);
}

/// Two renders' threads read the time before they publish, so an older submission can reach
/// the board after a newer one.
///
/// Fail-without-fix: the older submission replaces the newer as the board's newest, and a
/// helper reads the render as quiet since then.
#[test]
fn a_submission_older_than_the_newest_is_counted_and_queued_but_leaves_the_newest_as_it_was() {
    let newer = render_submissions_after_one_more(
        ProjectRenderSubmissionsBoardEntry::default(),
        RenderSubmission {
            frames_in_flight: 2,
            ..a_submission_at(150_000_000, 6_000_000)
        },
    );
    let published = render_submissions_after_one_more(
        newer,
        RenderSubmission {
            render_cadence_ns: 20_000_000,
            ..a_submission_at(100_000_000, 5_000_000)
        },
    );
    assert_eq!(published.submissions_published, 2);
    assert_eq!(published.newest_submitted_at_machine_ns, 150_000_000);
    assert_eq!(published.newest_render_cadence_ns, 16_000_000);
    assert_eq!(published.newest_gpu_execution_ns, 6_000_000);
    assert_eq!(published.frames_in_flight_at_the_newest, 2);
    assert_eq!(published.gpu_free_of_the_renders_at_machine_ns, 161_000_000);
}

/// An older submission the engine waited for says nothing of the newer one's work.
#[test]
fn an_older_submission_the_engine_waited_for_leaves_the_newer_one_s_work_expected() {
    let newer = render_submissions_after_one_more(
        ProjectRenderSubmissionsBoardEntry::default(),
        a_submission_at(150_000_000, 6_000_000),
    );
    let published = render_submissions_after_one_more(
        newer,
        RenderSubmission {
            completed_before_its_answer: true,
            ..a_submission_at(100_000_000, 5_000_000)
        },
    );
    assert_eq!(published.gpu_free_of_the_renders_at_machine_ns, 156_000_000);
}

#[test]
fn a_helper_reads_each_render_submission_its_engine_published_beside_the_clock() {
    use crate::core::context::{ProjectClockSpec, machine_monotonic_now_ns};
    use crate::iceoryx2::Iceoryx2Node;

    let service_name = format!(
        "streamlib-test/project-clock/{}",
        crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix()
    );
    let clock = ProjectClock::starting_at(ProjectClockSpec::real(), machine_monotonic_now_ns());
    let board = Iceoryx2Node::for_this_test_process()
        .create_project_clock_board(&service_name, clock.published())
        .expect("the engine creates its project's clock board");
    let clock = clock.published_on(board);
    let reader = Iceoryx2Node::for_this_test_process()
        .open_project_clock_board_reader(&service_name)
        .expect("a helper opens the board its engine named");
    assert_eq!(
        reader.read_the_render_submissions(),
        ProjectRenderSubmissionsBoardEntry::default(),
        "no render has submitted yet"
    );
    let clock_before = reader.read();

    clock.publish_a_render_submission(a_submission_at(100_000_000, 6_000_000));
    clock.publish_a_render_submission(a_submission_at(116_000_000, 6_000_000));

    let read = reader.read_the_render_submissions();
    assert_eq!(read.submissions_published, 2);
    assert_eq!(read.newest_submitted_at_machine_ns, 116_000_000);
    assert_eq!(read.gpu_free_of_the_renders_at_machine_ns, 122_000_000);
    assert_eq!(
        reader.read(),
        clock_before,
        "a render submission leaves the clock's entry as it was"
    );
}
