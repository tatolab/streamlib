// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A member of the beat whose helper stops while its tick, answered already,
//! waits to be submitted, and is started again.

use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    LONGEST_A_TEARDOWN_TAKES, LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, MemberOnTheBeat,
    ProjectWithNodesOnTheBeat, a_draw_handed_off_at_its_submit_through_a_ring_of, assert_it_ran,
    comes_to_hold, each_ticks_twice_together,
};
use super::retained_frame_program_under_test::{BLUE, BLUE_RGBA, GREEN, GREEN_RGBA};

/// Others may have been told of what an answered tick draws, so it is drawn
/// though its node stops first, and its teardown waits for no other member.
/// The member that stays waits for the stopped one no more, and shares its
/// submissions again once it is started again.
///
/// Fail-without-fix: leave the collection open as the member leaves, and the
/// teardown waits for the staying member's tick; or expect the member once it
/// left, and the staying member's tick is never submitted.
#[test]
fn a_member_stopped_once_answered_has_its_tick_drawn_and_joins_again_once_started() {
    let project = ProjectWithNodesOnTheBeat::stepping(&[("staying", 0), ("stopping", 0)]);
    let drawing = |node| {
        MemberOnTheBeat::drawing(
            node,
            &project,
            a_draw_handed_off_at_its_submit_through_a_ring_of(4),
        )
    };
    let [staying, stopping] = ["staying", "stopping"].map(drawing);
    each_ticks_twice_together(&[&staying, &stopping]);
    for member in [&staying, &stopping] {
        member.wait_until_its_ticks_are_over();
    }
    let submissions_made = || project.gpu.queue_submission_count();

    let submissions_before = submissions_made();
    let ticking = stopping.tick_on_its_thread(3, GREEN);
    assert!(
        comes_to_hold(LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, || {
            ticking.is_finished()
        }),
        "the tick is answered ahead of its submission"
    );
    assert_it_ran(&ticking.join().expect("the tick is answered").1);
    assert_eq!(
        submissions_made(),
        submissions_before,
        "it waits for the staying member"
    );
    let torn_down_in_time = std::thread::scope(|scope| {
        let tearing_down = scope.spawn(|| stopping.worker.tear_the_bridge_down());
        let torn_down_in_time =
            comes_to_hold(LONGEST_A_TEARDOWN_TAKES, || tearing_down.is_finished());
        // Let a tick still waiting compile, so the teardown ends either way.
        project
            .clock
            .frame_program_compile_point()
            .compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| true);
        torn_down_in_time
    });
    assert!(
        torn_down_in_time,
        "the teardown waits for the staying member's tick"
    );
    stopping.wait_until_its_ticks_are_over();
    stopping.helper.assert_every_pixel_of_is(
        &stopping.surface_id,
        GREEN_RGBA,
        "the tick answered before its node stopped is drawn",
    );

    let submissions_before = submissions_made();
    assert_it_ran(&staying.tick_on_its_thread(3, GREEN).join().unwrap().1);
    let submitted_without_the_stopped_one =
        comes_to_hold(LONGEST_A_TICK_TAKES_TO_HAND_ITS_WORK_IN, || {
            submissions_made() > submissions_before
        });
    project
        .clock
        .frame_program_compile_point()
        .compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| true);
    staying.wait_until_its_ticks_are_over();
    assert!(
        submitted_without_the_stopped_one,
        "the staying member waits for the one that left"
    );

    let started_again = drawing("stopping");
    let submissions_of_both_ticking = |tick_of_the_staying, tick_of_the_started_again| {
        let submissions_before = submissions_made();
        let both = [
            staying.tick_on_its_thread(tick_of_the_staying, BLUE),
            started_again.tick_on_its_thread(tick_of_the_started_again, BLUE),
        ];
        for ticking in both {
            assert_it_ran(&ticking.join().expect("the tick is answered").1);
        }
        for member in [&staying, &started_again] {
            member.wait_until_its_ticks_are_over();
        }
        submissions_made() - submissions_before
    };
    // Its first tick makes it a member again, too late for the staying one's
    // where that came first.
    submissions_of_both_ticking(4, 1);
    assert_eq!(submissions_of_both_ticking(5, 2), 1);
    started_again.helper.assert_every_pixel_of_is(
        &started_again.surface_id,
        BLUE_RGBA,
        "the member started again draws",
    );
}
