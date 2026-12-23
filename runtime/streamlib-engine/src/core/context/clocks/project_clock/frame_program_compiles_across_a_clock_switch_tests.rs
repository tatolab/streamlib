// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frame programs of a project whose clock goes into steps and out of them, as one sped up
//! past real time and slowed down again does: the steps are numbered apart from the beat's ticks.

use std::sync::Arc;
use std::time::Duration;

use super::collections_of_a_tick_of_the_beat::NodesOnTheBeatAndTheirLinks;
use super::frame_program_compile_point::{FrameProgramCompilePoint, HowACollectionCompiles};
use super::frame_program_compile_point_tests::{
    A_TURN_COMES_WITHIN, FREE_OF_THE_BARRIER, THE_FIRST_WORKER, TicksRun, answered_within,
    each_ticks_lately, hand_in, wait_until_a_tick_of_the_worker_is_collected,
};

/// Free of the barrier, with a cutoff no test here waits for.
const FREE_WITH_A_LONG_CUTOFF: HowACollectionCompiles =
    HowACollectionCompiles::ByItsCutoff(Duration::from_secs(60));

/// Two nodes at one depth tick together on the beat, then in a clock's steps, then on the beat
/// again. A tick waiting for the other node's as the clock switches is submitted as the first tick
/// after the switch comes, and from then on the two go together again, though the first step is
/// numbered below the beat's last tick.
///
/// Fail-without-fix: keep the collections open across a switch, and the step joins the tick of
/// the beat that waits, or is late for it; keep what each member ran, and each step is one the
/// members are long past, so every node's goes alone.
#[test]
fn members_go_together_again_once_the_clock_goes_into_steps_and_once_it_leaves_them() {
    const BY_THE_LEDGER: HowACollectionCompiles = HowACollectionCompiles::ByTheLedger;
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(NodesOnTheBeatAndTheirLinks {
        depth_of_each_node: [("a_render".to_owned(), 0), ("b_grade".to_owned(), 0)].into(),
        links: Vec::new(),
    });
    let ran = TicksRun::default();
    let both_hand_in = |tick, how| {
        let render = hand_in(&compile_point, "a_render", tick, how, &ran);
        wait_until_a_tick_of_the_worker_is_collected(&compile_point, "a_render", THE_FIRST_WORKER);
        let grade = hand_in(&compile_point, "b_grade", tick, how, &ran);
        for handed_in in [render, grade] {
            assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
        }
        ran.submissions_taken()
    };
    let together = [["a_render", "b_grade"]];
    each_ticks_lately(&compile_point, &["a_render", "b_grade"], &ran);
    assert_eq!(both_hand_in(600, FREE_WITH_A_LONG_CUTOFF), together);

    // The renderer's tick of the beat waits for the grade, which comes in the first step.
    let waiting = hand_in(
        &compile_point,
        "a_render",
        601,
        FREE_WITH_A_LONG_CUTOFF,
        &ran,
    );
    wait_until_a_tick_of_the_worker_is_collected(&compile_point, "a_render", THE_FIRST_WORKER);
    let first_step = hand_in(&compile_point, "b_grade", 0, BY_THE_LEDGER, &ran);
    assert!(answered_within(waiting, A_TURN_COMES_WITHIN).is_some());
    let first_step_of_the_other = hand_in(&compile_point, "a_render", 0, BY_THE_LEDGER, &ran);
    for handed_in in [first_step, first_step_of_the_other] {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(
        ran.submissions_taken(),
        [vec!["a_render"], vec!["a_render", "b_grade"]]
    );
    assert_eq!(both_hand_in(1, BY_THE_LEDGER), together);

    // The renderer's step waits for the grade, which comes on the beat.
    let waiting = hand_in(&compile_point, "a_render", 2, BY_THE_LEDGER, &ran);
    wait_until_a_tick_of_the_worker_is_collected(&compile_point, "a_render", THE_FIRST_WORKER);
    let first_tick = hand_in(&compile_point, "b_grade", 610, FREE_OF_THE_BARRIER, &ran);
    for handed_in in [waiting, first_tick] {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    let mut each_alone = ran.submissions_taken();
    each_alone.sort();
    assert_eq!(each_alone, [["a_render"], ["b_grade"]]);
    each_ticks_from(&compile_point, 611, &ran);
    assert_eq!(both_hand_in(613, FREE_WITH_A_LONG_CUTOFF), together);
}

/// Have each node tick on `first_tick` of the beat and the next, so each is expected in the
/// collections after.
fn each_ticks_from(compile_point: &Arc<FrameProgramCompilePoint>, first_tick: u64, ran: &TicksRun) {
    for tick in [first_tick, first_tick + 1] {
        for node in ["a_render", "b_grade"] {
            let handed_in = hand_in(compile_point, node, tick, FREE_OF_THE_BARRIER, ran);
            assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
        }
    }
    ran.taken();
}
