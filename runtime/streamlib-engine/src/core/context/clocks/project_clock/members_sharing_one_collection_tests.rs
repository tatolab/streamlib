// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Members that feed each other in one collection of a tick: how many
//! submissions a tick of the beat takes, whom a collection waits for, and what
//! has it submitted without them.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use streamlib_ipc_types::{FrameProgramTickAnswered, FrameProgramTickOutcome};

use super::collections_of_a_tick_of_the_beat::NodesOnTheBeatAndTheirLinks;
use super::frame_program_compile_point::{
    FrameProgramCompilePoint, FrameProgramWorkerNumber, HowACollectionCompiles,
};
use super::frame_program_compile_point_tests::{
    A_TURN_COMES_WITHIN, CUTOFF, FREE_OF_THE_BARRIER, THE_FIRST_WORKER, TicksRun, answered_within,
    each_ticks_lately, hand_in, hand_in_from_the_worker, hand_in_running,
    wait_until_a_tick_of_the_worker_is_collected,
};
use super::frame_program_ticks_submitted_together::WhenATickIsAnswered;

const BEHIND_THE_BARRIER: HowACollectionCompiles = HowACollectionCompiles::ByTheLedger;

/// Three members, each feeding the next, their ids in no order of their
/// depths.
const CHAIN: [&str; 3] = ["c_root", "a_middle", "b_leaf"];

/// `nodes`, each on the beat at a depth, and `links`.
fn nodes_and_links(nodes: &[(&str, u32)], links: &[(&str, &str)]) -> NodesOnTheBeatAndTheirLinks {
    NodesOnTheBeatAndTheirLinks {
        depth_of_each_node: nodes
            .iter()
            .map(|(node, depth)| ((*node).to_owned(), *depth))
            .collect(),
        links: links
            .iter()
            .map(|(source, destination)| ((*source).to_owned(), (*destination).to_owned()))
            .collect(),
    }
}

/// The compile point of a project of `nodes` and `links`.
fn a_compile_point(nodes: &[(&str, u32)], links: &[(&str, &str)]) -> Arc<FrameProgramCompilePoint> {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(nodes_and_links(nodes, links));
    compile_point
}

fn the_chains_compile_point() -> Arc<FrameProgramCompilePoint> {
    let [root, middle, leaf] = CHAIN;
    a_compile_point(
        &[(root, 0), (middle, 1), (leaf, 2)],
        &[(root, middle), (middle, leaf)],
    )
}

/// Hand in the tick `tick` of `node`, its helper answered already, and wait
/// until it is in an open collection or was submitted, as the node it feeds
/// runs only once it is answered.
fn hand_in_answered_already(
    compile_point: &Arc<FrameProgramCompilePoint>,
    node: &str,
    tick: u64,
    how: HowACollectionCompiles,
    ran: &TicksRun,
) -> JoinHandle<Option<FrameProgramTickAnswered>> {
    let already = WhenATickIsAnswered::Already;
    let answered = Arc::new(AtomicBool::new(false));
    let the_tick = ran.submitting_answered(node, (1, tick), already, {
        let answered = Arc::clone(&answered);
        move || answered.store(true, Ordering::SeqCst)
    });
    let handed_in = hand_in_running(compile_point, node, (1, tick), how, the_tick);
    let until = Instant::now() + A_TURN_COMES_WITHIN;
    while !answered.load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "{node}'s tick never ran");
        std::thread::sleep(Duration::from_millis(1));
    }
    handed_in
}

/// Run a step of the chain behind the barrier, each node running
/// `after_the_one_before` it was answered, and take the submissions made.
fn a_step_of_the_chain(
    compile_point: &Arc<FrameProgramCompilePoint>,
    tick: u64,
    after_the_one_before: Duration,
    ran: &TicksRun,
) -> Vec<Vec<String>> {
    let handed_in = CHAIN.map(|node| {
        std::thread::sleep(after_the_one_before);
        hand_in_answered_already(compile_point, node, tick, BEHIND_THE_BARRIER, ran)
    });
    for handed_in in handed_in {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    ran.submissions_taken()
}

/// A stepped chain of three members is one submission on every step, in the
/// order they feed each other rather than that of their ids, and the same
/// however long each takes to come.
///
/// Red with a collection to each depth: three submissions. Red with a cutoff
/// behind the barrier: more under load than idle. Red with ticks ordered by node
/// alone: the middle is submitted ahead of the root it reads.
#[test]
fn a_stepped_chain_of_three_makes_one_submission_a_step_under_load_as_idle() {
    let compile_point = the_chains_compile_point();
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &CHAIN, &ran);

    for (tick, after_the_one_before) in [
        (2, Duration::ZERO),
        (3, CUTOFF * 2),
        (4, Duration::ZERO),
        (5, CUTOFF),
    ] {
        assert_eq!(
            a_step_of_the_chain(&compile_point, tick, after_the_one_before, &ran),
            [CHAIN],
            "step {tick}, each node {after_the_one_before:?} after the one before"
        );
    }
}

/// Beside a steady member a tick is one submission, from the third on.
///
/// Red with no member expected: each tick is submitted as it comes, three
/// submissions in all.
#[test]
fn members_that_ran_both_ticks_before_share_one_submission_free_of_the_barrier() {
    let compile_point = the_chains_compile_point();
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &CHAIN, &ran);

    for tick in 2..=4 {
        let free = FREE_OF_THE_BARRIER;
        let handed_in = CHAIN.map(|node| {
            std::thread::sleep(CUTOFF / 10);
            hand_in_answered_already(&compile_point, node, tick, free, &ran)
        });
        for handed_in in handed_in {
            assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
        }
        assert_eq!(ran.submissions_taken(), [CHAIN], "tick {tick}");
    }
}

/// A steady member later than its tick's cutoff waits for the next tick, which
/// it shares: it does not cost each tick after a cutoff and a submission.
///
/// Red with the late member's tick waiting for the one it missed: it runs that
/// after all, alone, and is late again. Red with a member waited for by the
/// collection it is in: the second takes its whole cutoff.
#[test]
fn a_member_late_for_its_tick_shares_the_next() {
    let compile_point = a_compile_point(&[("late", 0), ("prompt", 0)], &[]);
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["late", "prompt"], &ran);
    let free = FREE_OF_THE_BARRIER;

    let missed = hand_in(&compile_point, "prompt", 2, free, &ran);
    assert!(answered_within(missed, A_TURN_COMES_WITHIN).is_some());
    let late = hand_in_answered_already(&compile_point, "late", 2, free, &ran);
    let next = hand_in_answered_already(&compile_point, "prompt", 3, free, &ran);
    for handed_in in [late, next] {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(
        ran.submissions_taken(),
        [vec!["prompt"], vec!["late", "prompt"]]
    );
    assert_eq!(compile_point.counted().compiles_at_their_cutoff, 1);
}

/// A member ticking every other time is waited for on no tick: neither the ones
/// it skips nor those it runs hold the quick member's.
///
/// Red with a member expected once it ran the tick before: each tick it skips
/// holds the quick member's for the cutoff.
#[test]
fn a_member_ticking_every_other_time_delays_no_other() {
    let compile_point = a_compile_point(&[("quick", 0), ("skipping", 0)], &[]);
    let ran = TicksRun::default();
    for tick in 1..=8 {
        let handed_in_at = Instant::now();
        let quick = hand_in(&compile_point, "quick", tick, FREE_OF_THE_BARRIER, &ran);
        assert!(answered_within(quick, A_TURN_COMES_WITHIN).is_some());
        assert!(
            handed_in_at.elapsed() < CUTOFF,
            "tick {tick} waited {:?}",
            handed_in_at.elapsed()
        );
        if tick % 2 == 0 {
            let skipping = hand_in(&compile_point, "skipping", tick, FREE_OF_THE_BARRIER, &ran);
            assert!(answered_within(skipping, A_TURN_COMES_WITHIN).is_some());
        }
    }
    assert_eq!(compile_point.counted().compiles_at_their_cutoff, 0);
}

/// A tick answered only once it is submitted waits for no member it feeds,
/// which can't run before its node is answered, and still waits for one at its
/// own depth.
///
/// Red with every member of the collection waited for: behind the barrier the
/// root waits for the leaf, and the leaf for the root's answer.
#[test]
fn a_tick_answered_once_submitted_waits_for_no_deeper_member() {
    let compile_point = a_compile_point(
        &[("a_root", 0), ("b_root", 0), ("leaf", 1)],
        &[("a_root", "leaf"), ("b_root", "leaf")],
    );
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["a_root", "b_root", "leaf"], &ran);

    let first = hand_in(&compile_point, "a_root", 2, BEHIND_THE_BARRIER, &ran);
    std::thread::sleep(CUTOFF);
    assert!(!first.is_finished(), "it waits for the member beside it");
    let second = hand_in(&compile_point, "b_root", 2, BEHIND_THE_BARRIER, &ran);
    for root in [first, second] {
        assert!(answered_within(root, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(ran.submissions_taken(), [["a_root", "b_root"]]);
}

/// A member with a second program to hand in while its worker is held by the
/// first has the first submitted: its next delta waits on the channel, and no
/// other member is waited for.
///
/// Red with the waiting delta not asked after: the worker waits for a member
/// that waits for the second program's picture.
#[test]
fn a_member_s_next_delta_waiting_has_its_tick_submitted() {
    let compile_point = the_chains_compile_point();
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &CHAIN, &ran);
    let [root, ..] = CHAIN;
    let a_delta_waits = Arc::new(AtomicBool::new(false));

    let first = {
        let (compile_point, a_delta_waits) =
            (Arc::clone(&compile_point), Arc::clone(&a_delta_waits));
        let already = WhenATickIsAnswered::Already;
        let the_tick = ran.submitting_answered(root, (1, 2), already, || {});
        std::thread::spawn(move || {
            compile_point.run_in_its_compile(
                root,
                THE_FIRST_WORKER,
                (1, 2, Some(2)),
                || BEHIND_THE_BARRIER,
                || a_delta_waits.load(Ordering::SeqCst),
                the_tick,
            );
        })
    };
    wait_until_a_tick_of_the_worker_is_collected(&compile_point, root, THE_FIRST_WORKER);
    std::thread::sleep(CUTOFF);
    assert!(!first.is_finished(), "it waits for the members it feeds");
    a_delta_waits.store(true, Ordering::SeqCst);

    answered_within(first, A_TURN_COMES_WITHIN);
    assert_eq!(ran.submissions_taken(), [[root]]);
}

/// Red with a member's second tick joining the collection its first is in: the
/// two are one submission, which the first waits for the second to join.
#[test]
fn a_member_s_second_tick_opens_the_next_collection() {
    let compile_point = the_chains_compile_point();
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &CHAIN, &ran);
    let [root, ..] = CHAIN;

    let first = hand_in_answered_already(&compile_point, root, 2, BEHIND_THE_BARRIER, &ran);
    let second = hand_in_answered_already(&compile_point, root, 3, BEHIND_THE_BARRIER, &ran);
    assert!(answered_within(first, A_TURN_COMES_WITHIN).is_some());
    assert!(!second.is_finished(), "it waits for the members it feeds");
    compile_point.compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| true);
    assert!(answered_within(second, A_TURN_COMES_WITHIN).is_some());
    assert_eq!(ran.submissions_taken(), [[root], [root]]);
}

/// Something outside a collection that needs what it writes has it submitted
/// without the members it waits for, as a CPU reader of a picture does.
///
/// Red with nothing to ask: the reader waits for a member that may wait for the
/// reader.
#[test]
fn a_collection_something_outside_waits_for_is_submitted_at_once() {
    let compile_point = the_chains_compile_point();
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &CHAIN, &ran);
    let [root, ..] = CHAIN;
    let (send_what_submits_it, what_submits_it) = std::sync::mpsc::channel();
    let submits = ran.submitting_answered(root, (1, 2), WhenATickIsAnswered::Already, || {});

    let handed_in = hand_in_running(
        &compile_point,
        root,
        (1, 2),
        BEHIND_THE_BARRIER,
        move |turn| {
            send_what_submits_it
                .send(turn.what_submits_its_compile())
                .expect("the test takes it");
            submits(turn)
        },
    );
    let what_submits_it = what_submits_it
        .recv_timeout(A_TURN_COMES_WITHIN)
        .expect("the tick runs");
    std::thread::sleep(CUTOFF);
    assert!(
        !handed_in.is_finished(),
        "it waits for the members it feeds"
    );
    let collection = what_submits_it.upgrade().expect("the collection is open");
    for _ in 0..2 {
        collection.have_the_reserved_write_submitted_now();
    }

    assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    assert_eq!(ran.submissions_taken(), [[root]]);
}

/// A member fed by a node off the GPU is in the next collection, so the one its
/// producer is in never waits for it: that node reads the producer's picture
/// before the member can run.
///
/// Red with one collection for every member: the producer waits for the member,
/// and the node between them for the producer's submission.
#[test]
fn a_member_past_a_node_off_the_gpu_is_never_waited_for() {
    let compile_point = a_compile_point(
        &[("root", 0), ("reader", 1), ("leaf", 2)],
        &[("root", "reader"), ("reader", "leaf")],
    );
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["root", "leaf"], &ran);

    for node in ["root", "leaf"] {
        let handed_in = hand_in_answered_already(&compile_point, node, 2, BEHIND_THE_BARRIER, &ran);
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(ran.submissions_taken(), [["root"], ["leaf"]]);
}

/// Wait until the tick `handed_in` is submitted, the ledger looking on and
/// reading no member as having finished the step.
fn ends_with_no_member_finished(
    compile_point: &FrameProgramCompilePoint,
    handed_in: JoinHandle<Option<FrameProgramTickAnswered>>,
) {
    let until = Instant::now() + A_TURN_COMES_WITHIN;
    while !handed_in.is_finished() {
        assert!(Instant::now() < until, "the step is held for good");
        compile_point
            .compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| false);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(handed_in.join().unwrap().is_some());
}

/// A member whose own code waits for its producer's picture where nothing tells
/// the engine so holds the step for the longest wait once: from then on none
/// waits for its ticks, until the graph changes.
///
/// Red without the longest wait: the step never ends. Red with the member
/// waited for again: each step is held for it.
#[test]
fn a_member_waited_for_too_long_holds_one_step_and_no_later_one() {
    const LONGEST_WAIT: Duration = Duration::from_millis(100);
    let compile_point = the_chains_compile_point();
    compile_point.wait_behind_the_barrier_at_most(LONGEST_WAIT);
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &CHAIN, &ran);
    let [root, middle, leaf] = CHAIN;

    for tick in 2..=4 {
        let the_first_two = [root, middle].map(|node| {
            hand_in_answered_already(&compile_point, node, tick, BEHIND_THE_BARRIER, &ran)
        });
        for handed_in in the_first_two {
            ends_with_no_member_finished(&compile_point, handed_in);
        }
        let last = hand_in_answered_already(&compile_point, leaf, tick, BEHIND_THE_BARRIER, &ran);
        ends_with_no_member_finished(&compile_point, last);
        assert_eq!(
            ran.submissions_taken(),
            [vec![root, middle], vec![leaf]],
            "step {tick}"
        );
        assert_eq!(
            compile_point
                .counted()
                .compiles_having_waited_too_long_for_a_member,
            1,
            "step {tick}"
        );
    }
}

/// A member slow to come beside a quick one at its depth, the root of the beat
/// or past it, holds the quick one's step once. A leaf the slow one feeds can't
/// run before it, so the quick one never waits for that either; the slow one
/// still does, and the two are submitted in the order they feed each other.
///
/// Red with the slow member waited for again: the quick one is held on every
/// step. Red with only the slow member itself waited for no more: the second
/// step is held for the leaf.
#[test]
fn a_member_waited_for_too_long_holds_the_one_beside_it_once() {
    const LONGEST_WAIT: Duration = Duration::from_millis(100);
    const ROOT: &str = "d_root";
    const QUICK: &str = "b_quick";
    const SLOW: &str = "c_slow";
    const LEAF: &str = "a_leaf";
    let beside_it_at_the_root = (
        a_compile_point(&[(QUICK, 0), (SLOW, 0), (LEAF, 1)], &[(SLOW, LEAF)]),
        vec![QUICK],
    );
    let beside_it_past_the_root = (
        a_compile_point(
            &[(ROOT, 0), (QUICK, 1), (SLOW, 1), (LEAF, 2)],
            &[(ROOT, QUICK), (ROOT, SLOW), (SLOW, LEAF)],
        ),
        vec![ROOT, QUICK],
    );
    for (compile_point, prompt) in [beside_it_at_the_root, beside_it_past_the_root] {
        compile_point.wait_behind_the_barrier_at_most(LONGEST_WAIT);
        let ran = TicksRun::default();
        let every_member = [prompt.as_slice(), &[SLOW, LEAF]].concat();
        each_ticks_lately(&compile_point, &every_member, &ran);

        for tick in 2..=4 {
            let each_hands_in = |nodes: &[&str]| -> Vec<_> {
                nodes
                    .iter()
                    .map(|node| {
                        hand_in_answered_already(
                            &compile_point,
                            node,
                            tick,
                            BEHIND_THE_BARRIER,
                            &ran,
                        )
                    })
                    .collect()
            };
            for handed_in in each_hands_in(&prompt) {
                ends_with_no_member_finished(&compile_point, handed_in);
            }
            for handed_in in each_hands_in(&[SLOW, LEAF]) {
                ends_with_no_member_finished(&compile_point, handed_in);
            }
            assert_eq!(
                ran.submissions_taken(),
                [prompt.clone(), vec![SLOW, LEAF]],
                "step {tick}"
            );
            assert_eq!(
                compile_point
                    .counted()
                    .compiles_having_waited_too_long_for_a_member,
                1,
                "step {tick}"
            );
        }
    }
}

/// A member that missed a step submitted without it comes first in the next,
/// and is still preparing as the one beside it joins: the two are of one tick
/// of the beat, so neither is waited for once both are in, and whichever comes
/// first in the step after waits for the other.
///
/// Red with each member's ticks counted apart: the first to come is taken for a
/// tick behind the other, and the two are submitted apart.
#[test]
fn a_member_already_in_a_collection_is_never_waited_for_by_it() {
    const LONGEST_WAIT: Duration = Duration::from_millis(100);
    let [steady, preparing] = ["a_steady", "b_preparing"];
    let compile_point = a_compile_point(&[(steady, 0), (preparing, 0)], &[]);
    compile_point.wait_behind_the_barrier_at_most(LONGEST_WAIT);
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &[steady, preparing], &ran);

    let submits = ran.submitting_answered(steady, (1, 2), WhenATickIsAnswered::Already, || {});
    let alone = hand_in_running(&compile_point, steady, (1, 2), BEHIND_THE_BARRIER, |turn| {
        turn.what_submits_its_compile()
            .upgrade()
            .expect("the tick is in it")
            .have_the_reserved_write_submitted_now();
        submits(turn)
    });
    assert!(answered_within(alone, A_TURN_COMES_WITHIN).is_some());
    assert_eq!(ran.submissions_taken(), [[steady]]);

    let (it_is_prepared, wait_until_prepared) = std::sync::mpsc::channel::<()>();
    let once_submitted = WhenATickIsAnswered::OnceSubmitted;
    let prepares = ran.submitting_answered(preparing, (1, 3), once_submitted, move || {
        wait_until_prepared
            .recv_timeout(A_TURN_COMES_WITHIN)
            .expect("the test lets it go on");
    });
    let first = hand_in_running(
        &compile_point,
        preparing,
        (1, 3),
        BEHIND_THE_BARRIER,
        prepares,
    );
    wait_until_a_tick_of_the_worker_is_collected(&compile_point, preparing, THE_FIRST_WORKER);
    let second = hand_in_answered_already(&compile_point, steady, 3, BEHIND_THE_BARRIER, &ran);
    it_is_prepared.send(()).expect("the tick waits for it");
    for handed_in in [first, second] {
        ends_with_no_member_finished(&compile_point, handed_in);
    }
    assert_eq!(ran.submissions_taken(), [[steady, preparing]]);

    let the_step_after = [preparing, steady]
        .map(|node| hand_in_answered_already(&compile_point, node, 4, BEHIND_THE_BARRIER, &ran));
    for handed_in in the_step_after {
        ends_with_no_member_finished(&compile_point, handed_in);
    }
    assert_eq!(ran.submissions_taken(), [[steady, preparing]]);
    assert_eq!(
        compile_point
            .counted()
            .compiles_having_waited_too_long_for_a_member,
        0
    );
}

/// A member's second program of the frame its first was of runs in the same
/// tick of the beat, which the member beside it has run: it waits for none.
///
/// Red with each program counted as another tick: the second waits for a member
/// that has finished the step.
#[test]
fn a_member_s_second_program_of_one_frame_is_in_the_same_tick() {
    const THE_FRAME: u64 = 7;
    let compile_point = a_compile_point(&[("beside", 0), ("scene", 0)], &[]);
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["beside", "scene"], &ran);
    let hand_in_the_frame = |node: &'static str, program_id: u64| {
        let compile_point = Arc::clone(&compile_point);
        let once_submitted = WhenATickIsAnswered::OnceSubmitted;
        let the_tick =
            ran.submitting_answered(node, (program_id, THE_FRAME), once_submitted, || {});
        std::thread::spawn(move || {
            compile_point.run_in_its_compile(
                node,
                THE_FIRST_WORKER,
                (program_id, THE_FRAME, Some(THE_FRAME as i64)),
                || BEHIND_THE_BARRIER,
                || false,
                the_tick,
            );
        })
    };

    for handed_in in [
        hand_in_the_frame("beside", 1),
        hand_in_the_frame("scene", 1),
    ] {
        answered_within(handed_in, A_TURN_COMES_WITHIN);
    }
    answered_within(hand_in_the_frame("scene", 2), A_TURN_COMES_WITHIN);
    assert_eq!(
        ran.submissions_taken(),
        [vec!["beside", "scene"], vec!["scene"]]
    );
}

/// An edit that moves members to other depths, with as many collections to a
/// tick as before, has the ticks already in submitted: what comes next is
/// ordered by the new depths, and they are not.
///
/// Red with only a change of the collections closing them: the tick waits for a
/// member now upstream of it.
#[test]
fn a_change_of_depth_alone_has_the_ticks_already_in_submitted() {
    let [first, second] = ["first", "second"];
    let compile_point = a_compile_point(&[(first, 0), (second, 1)], &[(first, second)]);
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &[first, second], &ran);

    let handed_in = hand_in_answered_already(&compile_point, first, 2, BEHIND_THE_BARRIER, &ran);
    compile_point.tell_the_nodes_on_the_beat(nodes_and_links(
        &[(first, 1), (second, 0)],
        &[(second, first)],
    ));
    assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    assert_eq!(ran.submissions_taken(), [[first]]);
}

/// A member waited for too long feeds one through a node off the GPU, which is
/// in the next collection: once the late one ran the step, the member beside
/// that one waits for it as for any other.
///
/// Red with the late member looked for among those of the collection asking,
/// where it never runs: what it feeds is held up for good, and costs a
/// submission of its own on every step.
#[test]
fn what_a_late_member_feeds_through_a_node_off_the_gpu_is_waited_for_once_it_ran() {
    let [quick, late] = ["quick", "late"];
    let [fed_by_the_quick, fed_by_the_late] = ["a_fed_by_the_quick", "b_fed_by_the_late"];
    let compile_point = a_compile_point(
        &[
            (quick, 0),
            (late, 0),
            ("reader_of_the_quick", 1),
            ("reader_of_the_late", 1),
            (fed_by_the_quick, 2),
            (fed_by_the_late, 2),
        ],
        &[
            (quick, "reader_of_the_quick"),
            ("reader_of_the_quick", fed_by_the_quick),
            (late, "reader_of_the_late"),
            ("reader_of_the_late", fed_by_the_late),
        ],
    );
    compile_point.wait_behind_the_barrier_at_most(Duration::from_millis(100));
    let ran = TicksRun::default();
    each_ticks_lately(
        &compile_point,
        &[quick, late, fed_by_the_quick, fed_by_the_late],
        &ran,
    );

    for tick in 2..=3 {
        let hand_in =
            |node| hand_in_answered_already(&compile_point, node, tick, BEHIND_THE_BARRIER, &ran);
        ends_with_no_member_finished(&compile_point, hand_in(quick));
        ends_with_no_member_finished(&compile_point, hand_in(late));
        let beside_what_the_late_one_feeds = hand_in(fed_by_the_quick);
        std::thread::sleep(CUTOFF / 3);
        assert!(
            !beside_what_the_late_one_feeds.is_finished(),
            "step {tick}: it waits for the member beside it, which can run now"
        );
        for handed_in in [beside_what_the_late_one_feeds, hand_in(fed_by_the_late)] {
            assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
        }
        assert_eq!(
            ran.submissions_taken(),
            [
                vec![quick],
                vec![late],
                vec![fed_by_the_quick, fed_by_the_late]
            ],
            "step {tick}"
        );
    }
}

/// A member waited for too long that leaves and is started again is waited for
/// as one that never was late.
///
/// Red with the member still marked late once it left: the other's tick is
/// submitted without it.
#[test]
fn a_late_member_started_again_is_waited_for() {
    let [quick, late] = ["a_quick", "b_late"];
    let compile_point = a_compile_point(&[(quick, 0), (late, 0)], &[]);
    compile_point.wait_behind_the_barrier_at_most(Duration::from_millis(100));
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &[quick, late], &ran);
    let the_quick_one_hands_in =
        |tick| hand_in_answered_already(&compile_point, quick, tick, BEHIND_THE_BARRIER, &ran);

    ends_with_no_member_finished(&compile_point, the_quick_one_hands_in(2));
    compile_point.a_member_leaves(late, THE_FIRST_WORKER);
    assert!(answered_within(the_quick_one_hands_in(3), A_TURN_COMES_WITHIN).is_some());
    let started_again = |tick| {
        let already = WhenATickIsAnswered::Already;
        hand_in_from_the_worker(
            &compile_point,
            late,
            FrameProgramWorkerNumber::numbered(1),
            (1, Some(tick as i64)),
            BEHIND_THE_BARRIER,
            ran.submitting_answered(late, (1, tick), already, || {}),
        )
    };
    assert!(answered_within(started_again(3), A_TURN_COMES_WITHIN).is_some());
    assert_eq!(ran.submissions_taken(), [[quick], [quick], [late]]);

    let waiting = the_quick_one_hands_in(4);
    std::thread::sleep(CUTOFF / 3);
    assert!(
        !waiting.is_finished(),
        "it waits for the member started again"
    );
    for handed_in in [waiting, started_again(4)] {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(ran.submissions_taken(), [[quick, late]]);
}

/// A member's tick that is skipped leaves its collection open to the others,
/// which wait for each other from the first of them on, not from the skipped
/// one.
///
/// Red with the skipped tick's time kept: past its cutoff the first of the
/// others is submitted alone at once.
#[test]
fn a_skipped_tick_takes_nothing_off_the_wait_of_the_others() {
    let [skipped, first, second] = ["skipped", "a_first", "b_second"];
    let compile_point = a_compile_point(&[(skipped, 0), (first, 0), (second, 0)], &[]);
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &[skipped, first, second], &ran);
    let cutoffs_before = compile_point.counted().compiles_at_their_cutoff;

    let drops_it = hand_in_running(
        &compile_point,
        skipped,
        (1, 2),
        FREE_OF_THE_BARRIER,
        |_turn| {
            let dropped = FrameProgramTickOutcome::DroppedAtTheFramesInFlightBudget;
            FrameProgramTickAnswered::of(1, 1, 2, dropped)
        },
    );
    assert!(answered_within(drops_it, A_TURN_COMES_WITHIN).is_some());
    std::thread::sleep(CUTOFF * 2);
    let the_others = [first, second]
        .map(|node| hand_in_answered_already(&compile_point, node, 2, FREE_OF_THE_BARRIER, &ran));
    for handed_in in the_others {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(ran.submissions_taken(), [[first, second]]);
    assert_eq!(
        compile_point.counted().compiles_at_their_cutoff,
        cutoffs_before
    );
}

/// A member that skips a tick and then comes first into the next is known to
/// have skipped it: no tick of the other's is held for it to its cutoff.
///
/// Red with each member's ticks counted rather than read off the beat: the
/// skipping member's second is taken for the tick it skipped, so it is expected
/// in the third, which it ran already.
#[test]
fn a_member_that_skipped_a_tick_is_never_waited_for_to_the_cutoff() {
    let [quick, skipping] = ["quick", "skipping"];
    let compile_point = a_compile_point(&[(quick, 0), (skipping, 0)], &[]);
    let ran = TicksRun::default();
    let free = FREE_OF_THE_BARRIER;
    for (node, tick) in [(quick, 1), (skipping, 1), (quick, 2)] {
        let alone = hand_in(&compile_point, node, tick, free, &ran);
        assert!(answered_within(alone, A_TURN_COMES_WITHIN).is_some());
    }
    let the_third =
        [skipping, quick].map(|node| hand_in_answered_already(&compile_point, node, 3, free, &ran));
    for handed_in in the_third {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(compile_point.counted().compiles_at_their_cutoff, 0);
    assert_eq!(
        ran.submissions_taken(),
        [
            vec![quick],
            vec![skipping],
            vec![quick],
            vec![quick, skipping]
        ]
    );
}

/// Two members running every tick share the third, though the one that came
/// last into the two before comes first into it.
///
/// Red with no member expected: the first into the third is submitted alone.
#[test]
fn two_steady_members_share_the_third_tick_whichever_comes_first() {
    let [quick, steady] = ["quick", "steady"];
    let compile_point = a_compile_point(&[(quick, 0), (steady, 0)], &[]);
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &[quick, steady], &ran);

    let the_third = [steady, quick]
        .map(|node| hand_in_answered_already(&compile_point, node, 2, FREE_OF_THE_BARRIER, &ran));
    for handed_in in the_third {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(ran.submissions_taken(), [[quick, steady]]);
}

/// Members on a beat whose ticks come to them two apart, as where every other
/// one is skipped by them all, share each: the last two ticks are the last two
/// any of them ran.
///
/// Red with the last two taken by their number: neither is ever expected.
#[test]
fn members_whose_ticks_rise_by_two_share_each() {
    let nodes = ["a", "b"];
    let compile_point = a_compile_point(&nodes.map(|node| (node, 0)), &[]);
    let ran = TicksRun::default();
    for tick in [10, 12] {
        for node in nodes {
            let alone = hand_in(&compile_point, node, tick, FREE_OF_THE_BARRIER, &ran);
            assert!(answered_within(alone, A_TURN_COMES_WITHIN).is_some());
        }
    }
    ran.submissions_taken();

    for tick in [14, 16] {
        let both = nodes.map(|node| {
            hand_in_answered_already(&compile_point, node, tick, FREE_OF_THE_BARRIER, &ran)
        });
        for handed_in in both {
            assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
        }
        assert_eq!(ran.submissions_taken(), [nodes], "tick {tick}");
    }
}

/// A run on no tick of the beat is submitted alone, waiting for no member, and
/// makes its node no member the others wait for.
///
/// Red with its node expected from then on: the steady member's tick waits for
/// it.
#[test]
fn a_run_on_no_tick_of_the_beat_holds_no_other_and_waits_for_none() {
    let [off, steady] = ["off", "steady"];
    let compile_point = a_compile_point(&[(off, 0), (steady, 0)], &[]);
    let ran = TicksRun::default();
    let runs_on_no_tick = || {
        hand_in_from_the_worker(
            &compile_point,
            off,
            THE_FIRST_WORKER,
            (1, None),
            BEHIND_THE_BARRIER,
            ran.submitting_answered(off, (1, 1), WhenATickIsAnswered::Already, || {}),
        )
    };
    assert!(answered_within(runs_on_no_tick(), A_TURN_COMES_WITHIN).is_some());
    let ticking = hand_in(&compile_point, steady, 1, BEHIND_THE_BARRIER, &ran);
    assert!(answered_within(ticking, A_TURN_COMES_WITHIN).is_some());
    assert!(answered_within(runs_on_no_tick(), A_TURN_COMES_WITHIN).is_some());
    assert_eq!(ran.submissions_taken(), [[off], [steady], [off]]);
}

/// A member's tick a tick of the beat on has the one before submitted, without
/// the member still missing from it.
///
/// Red with the later tick joining: two ticks of the beat are one submission.
#[test]
fn a_later_tick_of_the_beat_joins_no_collection_of_an_earlier_one() {
    let [first, missing, ahead] = ["a_first", "b_missing", "c_ahead"];
    let compile_point = a_compile_point(&[(first, 0), (missing, 0), (ahead, 0)], &[]);
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &[first, missing, ahead], &ran);
    let hand_in =
        |node, tick| hand_in_answered_already(&compile_point, node, tick, BEHIND_THE_BARRIER, &ran);

    let earlier = hand_in(first, 2);
    let later = hand_in(ahead, 3);
    assert!(answered_within(earlier, A_TURN_COMES_WITHIN).is_some());
    assert!(!later.is_finished(), "it waits for the others' tick");
    for handed_in in [later, hand_in(first, 3), hand_in(missing, 3)] {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(
        ran.submissions_taken(),
        [vec![first], vec![first, missing, ahead]]
    );
}

/// The steps behind the barrier count from the start again, so what each member
/// ran free of it says nothing of them.
///
/// Red with the ticks run before kept: each member is taken to have run the
/// step already, and the two are submitted apart.
#[test]
fn what_members_ran_free_of_the_barrier_is_forgotten_behind_it() {
    let nodes = ["a", "b"];
    let compile_point = a_compile_point(&nodes.map(|node| (node, 0)), &[]);
    let ran = TicksRun::default();
    for tick in [1_000, 1_001] {
        for node in nodes {
            let alone = hand_in(&compile_point, node, tick, FREE_OF_THE_BARRIER, &ran);
            assert!(answered_within(alone, A_TURN_COMES_WITHIN).is_some());
        }
    }
    ran.submissions_taken();

    let step = nodes
        .map(|node| hand_in_answered_already(&compile_point, node, 5, BEHIND_THE_BARRIER, &ran));
    for handed_in in step {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(ran.submissions_taken(), [nodes]);
}

/// A late member running two programs waits for the next tick once, with the
/// first: where nobody comes, the second is submitted at once.
///
/// Red with each program carried over to the next tick: the second waits a
/// cutoff of its own.
#[test]
fn a_late_member_s_second_program_waits_for_no_later_tick() {
    let compile_point = a_compile_point(&[("late", 0), ("prompt", 0)], &[]);
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["late", "prompt"], &ran);
    let hand_in = |node, program_id| {
        let the_tick =
            ran.submitting_answered(node, (program_id, 2), WhenATickIsAnswered::Already, || {});
        hand_in_running(
            &compile_point,
            node,
            (program_id, 2),
            FREE_OF_THE_BARRIER,
            the_tick,
        )
    };
    for (node, program_id) in [("prompt", 1), ("late", 1), ("late", 2)] {
        assert!(answered_within(hand_in(node, program_id), A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(compile_point.counted().compiles_at_their_cutoff, 2);
}

/// A late member's tick joins the open collection of the next, which waits on
/// for the member still missing from it; the tick it then has yet to run goes
/// with the one after.
///
/// Red with it submitted alone: two submissions. Red with the collection taken
/// to wait for the earlier tick: it is submitted without the member missing.
#[test]
fn an_earlier_tick_joins_the_open_collection_of_a_later_one() {
    let [first, late, missing] = ["a_first", "b_late", "c_missing"];
    let compile_point = a_compile_point(&[(first, 0), (late, 0), (missing, 0)], &[]);
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &[first, late, missing], &ran);
    let hand_in =
        |node, tick| hand_in_answered_already(&compile_point, node, tick, BEHIND_THE_BARRIER, &ran);

    let waiting = [hand_in(first, 3), hand_in(late, 2)];
    assert!(ran.submissions_taken().is_empty(), "one is missing");
    for handed_in in waiting.into_iter().chain([hand_in(missing, 3)]) {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    for handed_in in [hand_in(late, 3), hand_in(first, 4), hand_in(missing, 4)] {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }
    assert_eq!(ran.submissions_taken(), [[first, late, missing]; 2]);
}
