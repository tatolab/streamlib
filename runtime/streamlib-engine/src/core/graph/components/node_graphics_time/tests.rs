// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::time::Duration;

use super::{GraphicsTimeMeasuredOfANode, OTHER_PASSES, PASS_NAMES_TOLD_APART};
use crate::core::context::{GpuTimeOfAPass, PassListGpuTimes};

const A_SECOND_NS: u64 = 1_000_000_000;

fn a_list_of(passes: &[(&str, u64)]) -> PassListGpuTimes {
    PassListGpuTimes {
        gpu_time_of_each_pass: Some(
            passes
                .iter()
                .enumerate()
                .map(|(place, (name, milliseconds))| GpuTimeOfAPass {
                    place,
                    name: (*name).to_owned(),
                    time: Duration::from_millis(*milliseconds),
                })
                .collect(),
        ),
        gpu_execution: Some(Duration::from_millis(
            passes.iter().map(|(_, milliseconds)| milliseconds).sum(),
        )),
    }
}

fn averages_ms(measured: &GraphicsTimeMeasuredOfANode, now_ns: u64) -> (u128, Vec<(String, u128)>) {
    let told = measured.graphics_time_at(now_ns).unwrap();
    (
        told.each_frame.average.as_millis(),
        told.passes
            .into_iter()
            .map(|(name, times)| (name, times.average.as_millis()))
            .collect(),
    )
}

/// Fail-without-fix: note each list as a frame of its own, and a node drawing in two is shown at
/// half its time; let a frame's work that finishes after the next one's begins stand alone, and it
/// is too.
#[test]
fn the_lists_of_one_frame_are_added_up_though_the_next_frames_first_finished_between() {
    let measured = GraphicsTimeMeasuredOfANode::default();
    for frame in 1..=4 {
        measured.note_a_completed_list_at(Some(frame + 1), &a_list_of(&[("draw", 2)]), 0);
        measured.note_a_completed_list_at(
            Some(frame),
            &a_list_of(&[("blur", 1), ("blur", 3), ("", 5)]),
            0,
        );
    }

    let (each_frame, passes) = averages_ms(&measured, A_SECOND_NS);

    assert_eq!(passes[..2], [("blur".into(), 4), ("pass 3".into(), 5)]);
    assert_eq!(passes[2], ("draw".into(), 2));
    assert_eq!(each_frame, (9 + 3 * 11 + 2) / 5);
}

/// Fail-without-fix: keep the last frames of a helper that went away, and each frame of the one
/// after it is cut at its first list.
#[test]
fn a_node_that_starts_over_has_its_first_frames_added_up_as_any_other() {
    let measured = GraphicsTimeMeasuredOfANode::default();
    for frame in 500..502 {
        measured.note_a_completed_list_at(Some(frame), &a_list_of(&[("draw", 90)]), 0);
    }
    measured.note_that_the_node_starts_over();
    for frame in 1..=3 {
        measured.note_a_completed_list_at(Some(frame), &a_list_of(&[("draw", 2)]), 0);
        measured.note_a_completed_list_at(Some(frame), &a_list_of(&[("draw", 3)]), 0);
    }

    assert_eq!(
        averages_ms(&measured, A_SECOND_NS),
        (5, vec![("draw".into(), 5)])
    );
}

/// Fail-without-fix: wait for a next frame of work that names none, and it is never shown.
#[test]
fn work_submitted_for_no_frame_stands_alone() {
    let measured = GraphicsTimeMeasuredOfANode::default();
    measured.note_a_completed_list_at(None, &a_list_of(&[("bake", 7)]), 0);
    measured.note_a_completed_list_at(None, &a_list_of(&[("bake", 9)]), 0);

    assert_eq!(
        averages_ms(&measured, A_SECOND_NS),
        (8, vec![("bake".into(), 8)])
    );
}

/// Fail-without-fix: keep every name, and a node naming each pass anew grows without end; forget
/// none, and the ones it runs now are never told apart.
#[test]
fn names_past_the_most_told_apart_go_together_until_older_ones_are_no_longer_run() {
    let measured = GraphicsTimeMeasuredOfANode::default();
    let names: Vec<String> = (0..PASS_NAMES_TOLD_APART + 2)
        .map(|name| format!("pass of {name}"))
        .collect();
    let passes: Vec<(&str, u64)> = names.iter().map(|name| (name.as_str(), 2)).collect();
    measured.note_a_completed_list_at(None, &a_list_of(&passes), 0);

    let (_, told) = averages_ms(&measured, A_SECOND_NS);
    assert_eq!(told.len(), PASS_NAMES_TOLD_APART + 1);
    assert_eq!(told.last(), Some(&(OTHER_PASSES.to_owned(), 4)));

    let later = 20 * A_SECOND_NS;
    measured.note_a_completed_list_at(None, &a_list_of(&[("a new one", 3)]), later);
    assert_eq!(
        averages_ms(&measured, later).1,
        [("a new one".to_owned(), 3)]
    );
}

#[test]
fn a_queue_that_tells_no_times_and_a_node_idle_for_ten_seconds_show_none() {
    let measured = GraphicsTimeMeasuredOfANode::default();
    measured.note_a_completed_list_at(
        None,
        &PassListGpuTimes {
            gpu_time_of_each_pass: None,
            gpu_execution: None,
        },
        0,
    );
    assert_eq!(measured.graphics_time_at(0), None);

    measured.note_a_completed_list_at(None, &a_list_of(&[("draw", 2)]), 0);
    assert!(measured.graphics_time_at(0).is_some());
    assert_eq!(measured.graphics_time_at(10 * A_SECOND_NS), None);
}

/// Fail-without-fix: wait for later frames before showing one, and a node drawing now and then
/// shows nothing, or its last picture as if it had just drawn it.
#[test]
fn a_node_that_draws_seldom_shows_each_frame_when_it_was_drawn() {
    let measured = GraphicsTimeMeasuredOfANode::default();
    measured.note_a_completed_list_at(Some(1), &a_list_of(&[("draw", 4)]), 0);

    assert_eq!(averages_ms(&measured, A_SECOND_NS).0, 4);

    measured.note_a_completed_list_at(Some(2), &a_list_of(&[("draw", 6)]), 15 * A_SECOND_NS);
    assert_eq!(averages_ms(&measured, 16 * A_SECOND_NS).0, 6);
    assert_eq!(measured.graphics_time_at(25 * A_SECOND_NS), None);
}

/// Fail-without-fix: hold two frames alone, and work finishing two frames late counts as a frame
/// of its own, which halves the node's time.
#[test]
fn work_that_finishes_after_the_next_two_frames_still_counts_to_its_own() {
    let measured = GraphicsTimeMeasuredOfANode::default();
    for frame in 1..=6 {
        measured.note_a_completed_list_at(Some(frame + 2), &a_list_of(&[("draw", 2)]), 0);
        measured.note_a_completed_list_at(Some(frame), &a_list_of(&[("simulate", 8)]), 0);
    }

    assert_eq!(
        averages_ms(&measured, A_SECOND_NS).0,
        (2 * 8 + 4 * 10 + 2 * 2) / 8
    );
}

#[test]
fn the_work_of_a_second_is_what_completed_in_it() {
    let measured = GraphicsTimeMeasuredOfANode::default();
    for (completed_at_ns, ms) in [
        (A_SECOND_NS / 2, 1),
        (A_SECOND_NS, 2),
        (A_SECOND_NS + 1, 3),
        (3 * A_SECOND_NS, 9),
    ] {
        measured.note_a_completed_list_at(None, &a_list_of(&[("draw", ms)]), completed_at_ns);
    }
    let in_second = |ended: u64| measured.in_the_second_that_ended_at(ended * A_SECOND_NS);
    assert_eq!(in_second(2), Some(Duration::from_millis(5)));
    assert_eq!(in_second(3), None, "nothing completed in it");
    assert_eq!(in_second(4), Some(Duration::from_millis(9)));
    assert_eq!(in_second(1), None, "let go of");
}
