// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{
    AFrameAnswered, a_call_is_followed_by_a_wait_for_room, note_the_answer_to_a_frame,
    run_as_the_next_call_of_the_per_frame_function, the_next_frame_may_have_no_room,
};

/// The latest call says whether the next may find no room: a frame of it
/// was dropped, or left two or more on the GPU, whatever a later one of it
/// left; what was drawn outside a call says nothing.
#[test]
fn a_call_that_left_the_gpu_full_or_was_dropped_has_the_next_wait_for_room() {
    use AFrameAnswered::{DroppedForWantOfRoom, WithFramesInFlight};
    for (answers, may_have_no_room) in [
        (vec![], false),
        (vec![WithFramesInFlight(1)], false),
        (vec![WithFramesInFlight(2), WithFramesInFlight(0)], true),
        (vec![DroppedForWantOfRoom], true),
    ] {
        run_as_the_next_call_of_the_per_frame_function(|| {
            answers.iter().copied().for_each(note_the_answer_to_a_frame);
        });
        assert_eq!(
            the_next_frame_may_have_no_room(),
            may_have_no_room,
            "{answers:?}"
        );
    }
    run_as_the_next_call_of_the_per_frame_function(|| {});
    note_the_answer_to_a_frame(DroppedForWantOfRoom);
    assert!(!the_next_frame_may_have_no_room());
}

/// Fail-without-fix: take a call counted on the step ledger for one behind the
/// step barrier, and no reactive node of a live project waits for room.
#[test]
fn a_reactive_node_of_a_live_project_waits_for_room_too() {
    let (counted, may_step, keeps_its_own_time) = (true, true, true);
    for (call, waits) in [
        ((counted, !may_step, !keeps_its_own_time), true),
        ((!counted, !may_step, !keeps_its_own_time), true),
        ((!counted, may_step, !keeps_its_own_time), true),
        ((counted, may_step, !keeps_its_own_time), false),
        ((!counted, !may_step, keeps_its_own_time), false),
    ] {
        let (counted, may_step, keeps_its_own_time) = call;
        assert_eq!(
            a_call_is_followed_by_a_wait_for_room(counted, may_step, keeps_its_own_time),
            waits,
            "{call:?}"
        );
    }
}
