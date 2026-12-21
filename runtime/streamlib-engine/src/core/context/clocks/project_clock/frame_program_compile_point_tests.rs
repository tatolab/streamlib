// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use streamlib_ipc_types::{FrameProgramTickAnswered, FrameProgramTickOutcome};

use super::frame_program_compile_point::{
    FrameProgramCompilePoint, FrameProgramCompilesCounted, FrameProgramTickAtTheCompilePoint,
    HowACollectionCompiles,
};

const CUTOFF: Duration = Duration::from_millis(150);
const FREE_OF_THE_BARRIER: HowACollectionCompiles = HowACollectionCompiles::ByItsCutoff(CUTOFF);

fn the_depths(depths: &[(&str, u32)]) -> BTreeMap<String, u32> {
    depths
        .iter()
        .map(|(node, depth)| ((*node).to_owned(), *depth))
        .collect()
}

/// The order ticks ran in, by node.
#[derive(Clone, Default)]
struct TicksRun(Arc<Mutex<Vec<String>>>);

impl TicksRun {
    fn taken(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock())
    }
}

/// Hand in a tick of `node`'s program 1, numbered `tick`, on a thread of its
/// own, compiling as `how` says; the thread answers what became of it.
fn hand_in(
    compile_point: &Arc<FrameProgramCompilePoint>,
    node: &str,
    tick: u64,
    how: HowACollectionCompiles,
    ran: &TicksRun,
) -> JoinHandle<Option<FrameProgramTickAnswered>> {
    hand_in_a_tick_of_the_program(compile_point, node, 1, tick, how, ran)
}

/// [`hand_in`] for the program `program_id`.
fn hand_in_a_tick_of_the_program(
    compile_point: &Arc<FrameProgramCompilePoint>,
    node: &str,
    program_id: u64,
    tick: u64,
    how: HowACollectionCompiles,
    ran: &TicksRun,
) -> JoinHandle<Option<FrameProgramTickAnswered>> {
    let compile_point = Arc::clone(compile_point);
    let node = node.to_owned();
    let ran = ran.clone();
    std::thread::spawn(move || {
        let node_of_the_run = node.clone();
        match compile_point.run_in_its_compile(
            &node,
            program_id,
            move || how,
            move || {
                Box::new(move || {
                    ran.0.lock().push(node_of_the_run);
                    FrameProgramTickAnswered::of(
                        program_id,
                        1,
                        tick,
                        FrameProgramTickOutcome::Submitted,
                    )
                })
            },
        ) {
            FrameProgramTickAtTheCompilePoint::Answered(answered) => Some(*answered),
            FrameProgramTickAtTheCompilePoint::NotAMember
            | FrameProgramTickAtTheCompilePoint::Withdrawn => None,
        }
    })
}

/// Have each of `nodes` tick twice, together, free of the barrier: the
/// first ticks may compile apart, as no member is expected yet, and the
/// second compile together, so each is expected in the collections after.
fn each_ticks_lately(
    compile_point: &Arc<FrameProgramCompilePoint>,
    nodes: &[&str],
    ran: &TicksRun,
) {
    for tick in [1, 1] {
        let handed_in: Vec<_> = nodes
            .iter()
            .map(|node| hand_in(compile_point, node, tick, FREE_OF_THE_BARRIER, ran))
            .collect();
        for handed_in in handed_in {
            assert!(handed_in.join().unwrap().is_some());
        }
    }
    ran.taken();
}

/// A node the step coordinator did not place on the beat is no member: its
/// tick is never made, and is left to its caller to run.
///
/// Red without the check: the tick waits in a collection no one compiles.
#[test]
fn a_tick_of_a_node_not_on_the_beat_is_left_to_its_caller() {
    let compile_point = FrameProgramCompilePoint::default();
    compile_point.tell_the_depths_on_the_beat(the_depths(&[("on_the_beat", 0)]));

    let left_to_its_caller = compile_point.run_in_its_compile(
        "off_the_beat",
        1,
        || FREE_OF_THE_BARRIER,
        || panic!("the tick of a node off the beat is never made"),
    );

    assert!(matches!(
        left_to_its_caller,
        FrameProgramTickAtTheCompilePoint::NotAMember
    ));
    assert_eq!(
        compile_point.counted(),
        FrameProgramCompilesCounted::default()
    );
}

/// Two members at one depth that both ticked lately are compiled together
/// once both are in, in node order whichever came first, and not at the
/// cutoff.
///
/// Red without the expected set: each tick compiles alone as it arrives.
#[test]
fn members_at_one_depth_compile_together_in_node_order_once_every_one_is_in() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_depths_on_the_beat(the_depths(&[("b_grade", 0), ("a_render", 0)]));
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["a_render", "b_grade"], &ran);
    let before = compile_point.counted();

    let grade = hand_in(&compile_point, "b_grade", 2, FREE_OF_THE_BARRIER, &ran);
    std::thread::sleep(CUTOFF / 3);
    let render = hand_in(&compile_point, "a_render", 2, FREE_OF_THE_BARRIER, &ran);
    assert_eq!(grade.join().unwrap().map(|answered| answered.tick), Some(2));
    assert_eq!(
        render.join().unwrap().map(|answered| answered.tick),
        Some(2)
    );

    assert_eq!(ran.taken(), ["a_render", "b_grade"]);
    let after = compile_point.counted();
    assert_eq!(after.compiles - before.compiles, 1);
    assert_eq!(after.ticks_compiled - before.ticks_compiled, 2);
    assert_eq!(
        after.compiles_at_their_cutoff,
        before.compiles_at_their_cutoff
    );
}

/// A member with two programs hands their ticks in one after the other, as
/// its worker does: each tick finds the member in, so none waits for the
/// cutoff for a tick of the other program, which cannot come until it is
/// answered.
///
/// Red with each program expected on its own: every collection waits for
/// the other program's tick and compiles at its cutoff.
#[test]
fn a_member_ticking_two_programs_in_turn_never_waits_for_its_cutoff() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_depths_on_the_beat(the_depths(&[("scene", 0)]));
    let ran = TicksRun::default();

    for tick in 1..=3 {
        for program_id in [1, 2] {
            let answered = hand_in_a_tick_of_the_program(
                &compile_point,
                "scene",
                program_id,
                tick,
                FREE_OF_THE_BARRIER,
                &ran,
            )
            .join()
            .unwrap()
            .expect("the tick is answered");
            assert_eq!((answered.program_id, answered.tick), (program_id, tick));
        }
    }

    let counted = compile_point.counted();
    assert_eq!(counted.ticks_compiled, 6, "{counted:?}");
    assert_eq!(counted.compiles_at_their_cutoff, 0, "{counted:?}");
}

/// A member whose helper was killed hands no tick in: the other member's
/// tick is compiled at its cutoff, never later, and once the killed member
/// has missed the collections it was expected in, the other's ticks compile
/// as they arrive.
///
/// Red without the cutoff: the live member's tick waits for good.
#[test]
fn a_killed_members_absence_delays_no_tick_past_its_cutoff() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_depths_on_the_beat(the_depths(&[("killed", 0), ("live", 0)]));
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["killed", "live"], &ran);
    let cutoffs_before = compile_point.counted().compiles_at_their_cutoff;

    let mut waits = Vec::new();
    for tick in 2..=4 {
        let handed_in_at = Instant::now();
        let answered = hand_in(&compile_point, "live", tick, FREE_OF_THE_BARRIER, &ran)
            .join()
            .unwrap();
        assert_eq!(answered.map(|answered| answered.tick), Some(tick));
        waits.push(handed_in_at.elapsed());
    }

    let slack = Duration::from_millis(100);
    assert!(
        waits.iter().all(|waited| *waited < CUTOFF + slack),
        "no tick waits past its cutoff: {waits:?}"
    );
    assert!(waits[0] >= CUTOFF && waits[1] >= CUTOFF, "{waits:?}");
    assert!(
        waits[2] < CUTOFF,
        "a member gone for two collections is expected no more: {waits:?}"
    );
    assert_eq!(
        compile_point.counted().compiles_at_their_cutoff - cutoffs_before,
        2
    );
}

/// A member that leaves, as its helper is torn down, is expected no more: a
/// collection waiting on it compiles at once, and its own tick still waiting
/// is taken back unrun.
///
/// Red without the leave: the collection waits for its cutoff, and the
/// leaving member's tick runs after its helper is gone.
#[test]
fn a_member_leaving_releases_the_collection_and_takes_its_tick_back() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_depths_on_the_beat(the_depths(&[("leaving", 0), ("staying", 0)]));
    let ran = TicksRun::default();
    let behind_the_barrier = HowACollectionCompiles::ByTheLedger;
    // Behind the barrier only the ledger tells a member finished; the
    // members first tick free of it, so each is a member before the test.
    each_ticks_lately(&compile_point, &["leaving", "staying"], &ran);

    let staying = hand_in(&compile_point, "staying", 2, behind_the_barrier, &ran);
    std::thread::sleep(Duration::from_millis(50));
    assert!(!staying.is_finished(), "it waits for the leaving member");
    compile_point.a_member_leaves("leaving");
    assert_eq!(
        staying.join().unwrap().map(|answered| answered.tick),
        Some(2)
    );

    let leaving = {
        let compile_point = Arc::clone(&compile_point);
        std::thread::spawn(move || {
            compile_point.run_in_its_compile(
                "leaving",
                1,
                || HowACollectionCompiles::ByTheLedger,
                || Box::new(|| panic!("a tick taken back never runs")),
            )
        })
    };
    std::thread::sleep(Duration::from_millis(50));
    assert!(!leaving.is_finished(), "it waits for the staying member");
    compile_point.a_member_leaves("leaving");

    assert!(matches!(
        leaving.join().unwrap(),
        FrameProgramTickAtTheCompilePoint::Withdrawn
    ));
    assert_eq!(compile_point.counted().ticks_withdrawn, 1);
    assert_eq!(ran.taken(), ["staying"]);
}

/// Behind the step barrier a collection never compiles at a cutoff: it waits
/// for the ledger, and compiles once the absent member finished the step.
///
/// Red with a cutoff behind the barrier: the tick compiles alone before the
/// ledger says anything.
#[test]
fn behind_the_barrier_a_collection_waits_for_the_ledger_and_takes_no_cutoff() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_depths_on_the_beat(the_depths(&[("absent", 0), ("in", 0)]));
    let ran = TicksRun::default();
    let behind_the_barrier = HowACollectionCompiles::ByTheLedger;
    // Behind the barrier only the ledger tells a member finished; the
    // members first tick free of it, so each is a member before the test.
    each_ticks_lately(&compile_point, &["absent", "in"], &ran);
    let before = compile_point.counted();

    let in_tick = hand_in(&compile_point, "in", 2, behind_the_barrier, &ran);
    std::thread::sleep(CUTOFF * 2);
    compile_point.compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| false);
    assert!(!in_tick.is_finished(), "nothing compiles before the ledger");
    compile_point.compile_each_collection_the_rest_of_whose_members_finished_the_step(|node| {
        node == "absent"
    });

    assert_eq!(
        in_tick.join().unwrap().map(|answered| answered.tick),
        Some(2)
    );
    let counted = compile_point.counted();
    assert_eq!(
        counted.compiles_at_their_cutoff,
        before.compiles_at_their_cutoff
    );
    assert_eq!(
        counted.compiles_once_the_rest_finished_the_step
            - before.compiles_once_the_rest_finished_the_step,
        1
    );
}

/// Collections at different depths compile apart: a follower's tick is never
/// held by a root's.
///
/// Red with one collection for every depth: the follower waits for the root.
#[test]
fn each_depth_collects_its_own_ticks() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_depths_on_the_beat(the_depths(&[("root", 0), ("follower", 1)]));
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["root", "follower"], &ran);

    let handed_in_at = Instant::now();
    let follower = hand_in(&compile_point, "follower", 2, FREE_OF_THE_BARRIER, &ran);
    assert!(follower.join().unwrap().is_some());
    assert!(handed_in_at.elapsed() < CUTOFF);
}

/// A tick that panics in a compile run on another member's thread panics on
/// its own node's thread, and every other tick of the compile is answered.
///
/// Red without the catch: the compiling thread dies and every other tick of
/// the collection waits for good.
#[test]
fn a_tick_that_panics_panics_on_its_own_nodes_thread_only() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_depths_on_the_beat(the_depths(&[("a_panicking", 0), ("b_sound", 0)]));
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["a_panicking", "b_sound"], &ran);

    let panicking = {
        let compile_point = Arc::clone(&compile_point);
        std::thread::spawn(move || {
            compile_point.run_in_its_compile(
                "a_panicking",
                1,
                || FREE_OF_THE_BARRIER,
                || Box::new(|| panic!("the tick fails")),
            );
        })
    };
    std::thread::sleep(Duration::from_millis(20));
    let sound = hand_in(&compile_point, "b_sound", 2, FREE_OF_THE_BARRIER, &ran);

    assert_eq!(sound.join().unwrap().map(|answered| answered.tick), Some(2));
    let panic = panicking
        .join()
        .expect_err("the panicking tick panics on its own thread");
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"the tick fails"));
}
